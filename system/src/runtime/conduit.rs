//! Bay A as a game sees it, and the Conduit DMA engine.
//!
//! The disc's file table is read once at launch. Reads go through the
//! Conduit's 4 channels but share one drive head: each request waits for the
//! drive, seeks (about 110 ms on average, longer across the disc), then
//! transfers at the 6x DVD rate for its position (3 MB/s inside, 8 MB/s at
//! the edge). A drive idle for 20 s spins down and takes 1.5 s to spin back
//! up. Compressed reads are unpacked by the hardware LZ unit at ~40 MB/s.
//! Destinations are rounded down to 32 bytes, as on the real DMA engine.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use lumen::{conduit as cd, hw, lz};

use crate::drive::{self, Source};

#[derive(Clone, Debug)]
pub struct DiscFile {
    pub path: String,
    pub lba: u32,
    pub size: u32,
    /// Where the bytes come from on the host.
    host: HostLoc,
}

#[derive(Clone, Debug)]
enum HostLoc {
    /// A file in a folder "disc".
    File(PathBuf),
    /// Byte offset in an image or device.
    Image(PathBuf, u64),
}

pub struct Disc {
    pub files: Vec<DiscFile>,
    /// Highest sector in use, for the speed curve.
    pub span: u32,
}

const DVD_SECTORS: f64 = 2_295_104.0;

impl Disc {
    pub fn empty() -> Disc {
        Disc { files: Vec::new(), span: 1 }
    }

    pub fn open(src: &Source) -> Disc {
        let mut files = Vec::new();
        match src {
            Source::Folder(root) => {
                let mut all = Vec::new();
                walk(root, root, &mut all);
                all.sort();
                // Lay files out after the system area, in name order.
                let mut lba = 32u32;
                for rel in all {
                    let p = root.join(&rel);
                    let size = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0) as u32;
                    files.push(DiscFile { path: rel, lba, size, host: HostLoc::File(p) });
                    lba += size.div_ceil(hw::SECTOR).max(1);
                }
            }
            Source::Image(p) | Source::Device(p) => {
                if let Ok(f) = File::open(p) {
                    let cell = std::cell::RefCell::new(f);
                    let read = |lba: u32, buf: &mut [u8]| {
                        let mut f = cell.borrow_mut();
                        f.seek(SeekFrom::Start(lba as u64 * 2048)).is_ok() && f.read_exact(buf).is_ok()
                    };
                    if let Some((_, lba, size)) = drive::iso_root(&read) {
                        iso_walk(&read, lba, size, "", p, &mut files, 0);
                    }
                }
            }
        }
        let span = files.iter().map(|f| f.lba + f.size.div_ceil(hw::SECTOR)).max().unwrap_or(1);
        Disc { files, span }
    }

    pub fn find(&self, path: &str) -> Option<usize> {
        let path = path.trim_start_matches('/');
        self.files.iter().position(|f| f.path.eq_ignore_ascii_case(path))
    }

    pub fn read(&self, file: usize, offset: u32, len: u32) -> Option<Vec<u8>> {
        let f = self.files.get(file)?;
        let len = len.min(f.size.saturating_sub(offset)) as usize;
        let mut buf = vec![0u8; len];
        match &f.host {
            HostLoc::File(p) => {
                let mut h = File::open(p).ok()?;
                h.seek(SeekFrom::Start(offset as u64)).ok()?;
                h.read_exact(&mut buf).ok()?;
            }
            HostLoc::Image(p, base) => {
                let mut h = File::open(p).ok()?;
                h.seek(SeekFrom::Start(base + offset as u64)).ok()?;
                h.read_exact(&mut buf).ok()?;
            }
        }
        Some(buf)
    }
}

fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(root, &p, out);
        } else if let Ok(rel) = p.strip_prefix(root) {
            out.push(rel.to_string_lossy().replace('\\', "/"));
        }
    }
}

fn iso_walk(read: &dyn Fn(u32, &mut [u8]) -> bool, lba: u32, size: u32, prefix: &str, img: &Path, out: &mut Vec<DiscFile>, depth: u32) {
    if depth > 8 {
        return;
    }
    for e in drive::iso_dir(read, lba, size) {
        let path = if prefix.is_empty() { e.name.clone() } else { format!("{}/{}", prefix, e.name) };
        if e.dir {
            iso_walk(read, e.lba, e.size, &path, img, out, depth + 1);
        } else {
            out.push(DiscFile { path, lba: e.lba, size: e.size, host: HostLoc::Image(img.to_path_buf(), e.lba as u64 * 2048) });
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Request {
    file: usize,
    offset: u32,
    len: u32,
    dest: u32,
    flags: u32,
    done_at: u64,
    busy: bool,
    status: i32,
    /// bytes written to RAM
    result: u32,
}

/// Where the game's files are: the disc in Bay A, or installed on the HDD
/// module or the Network module's cache drive (both ~25 MB/s, ~12 ms seeks).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Medium {
    #[default]
    Disc,
    Hdd,
    Cache,
}

impl Medium {
    /// As the SDK's `sys_source` reports it.
    pub fn code(self) -> i32 {
        match self {
            Medium::Disc => lumen::source::DISC,
            Medium::Hdd => lumen::source::HDD,
            Medium::Cache => lumen::source::CACHE,
        }
    }
}

pub struct Conduit {
    pub disc: Disc,
    pub medium: Medium,
    /// Whether the game's disc is in Bay A. Reads from a disc that isn't
    /// there fail (installed games don't need it).
    pub present: bool,
    ch: [Request; cd::CHANNELS as usize],
    /// Absolute time (CPU cycles) the drive is free.
    drive_free: u64,
    head: u32,
    /// Total bytes read, for the performance overlay.
    pub bytes: u64,
}

const MS: u64 = hw::CPU_HZ / 1000;

impl Conduit {
    pub fn new(disc: Disc) -> Conduit {
        Conduit { disc, medium: Medium::Disc, present: true, ch: [Request::default(); cd::CHANNELS as usize], drive_free: 0, head: 0, bytes: 0 }
    }

    pub fn busy(&self) -> bool {
        self.ch.iter().any(|c| c.busy)
    }

    /// Starts a read. `now` is the console's clock in CPU cycles.
    pub fn read(&mut self, now: u64, ch: u32, file: i32, offset: u32, dest: u32, len: u32, flags: u32) -> i32 {
        let Some(slot) = self.ch.get(ch as usize) else { return cd::ERROR };
        if slot.busy {
            return cd::ERROR;
        }
        if !self.readable() {
            self.ch[ch as usize] = Request { status: cd::ERROR, ..Request::default() };
            return cd::ERROR;
        }
        let Some(f) = (file >= 0).then(|| self.disc.files.get(file as usize)).flatten() else {
            self.ch[ch as usize] = Request { status: cd::ERROR, ..Request::default() };
            return cd::ERROR;
        };
        let lba = f.lba + offset / hw::SECTOR;
        let len = len.min(f.size.saturating_sub(offset));
        let start = now.max(self.drive_free);
        // spin-up after 20 s idle
        let dist = (lba as f64 - self.head as f64).abs() / DVD_SECTORS;
        let (spin, seek, mb_s) = if self.medium == Medium::Disc {
            let spin = if start.saturating_sub(self.drive_free) > 20 * 1000 * MS { 1500 * MS } else { 0 };
            let seek = if dist < 1e-6 { 0 } else { ((25.0 + 230.0 * dist.sqrt()) * MS as f64) as u64 };
            (spin, seek, 3.0 + 5.0 * (lba as f64 / DVD_SECTORS).min(1.0))
        } else {
            // a hard drive: always spinning, quick seeks, one speed
            let seek = if dist < 1e-6 { 0 } else { ((4.0 + 14.0 * dist.sqrt()) * MS as f64) as u64 };
            (0, seek, 25.0)
        };
        let xfer = (len as f64 / (mb_s * 1e6) * hw::CPU_HZ as f64) as u64;
        let mut busy = spin + seek + xfer;
        if flags & cd::LZ != 0 {
            // unpacked as it streams; the LZ unit runs at ~40 MB/s of output
            let out = (len as f64 * 2.5) / 40e6 * hw::CPU_HZ as f64;
            busy = busy.max(spin + seek + out as u64);
        }
        self.drive_free = start + busy;
        self.head = lba + len.div_ceil(hw::SECTOR);
        self.ch[ch as usize] = Request {
            file: file as usize,
            offset,
            len,
            dest: dest & !(hw::DMA_ALIGN - 1),
            flags,
            done_at: start + busy,
            busy: true,
            status: cd::BUSY,
            result: 0,
        };
        0
    }

    fn readable(&self) -> bool {
        self.present || self.medium != Medium::Disc
    }

    /// Completes transfers whose time has come, writing into RAM.
    pub fn update(&mut self, now: u64, mem: &mut [u8]) {
        for i in 0..self.ch.len() {
            let r = self.ch[i];
            if r.busy && !self.readable() {
                // the disc came out mid-read
                self.ch[i] = Request { status: cd::ERROR, ..Request::default() };
                continue;
            }
            if !r.busy || r.done_at > now {
                continue;
            }
            let data = self.disc.read(r.file, r.offset, r.len).and_then(|d| if r.flags & cd::LZ != 0 { lz::decompress(&d) } else { Some(d) });
            let req = &mut self.ch[i];
            req.busy = false;
            match data {
                Some(d) => {
                    let a = r.dest as usize;
                    match mem.get_mut(a..a + d.len()) {
                        Some(dst) => {
                            dst.copy_from_slice(&d);
                            req.status = cd::DONE;
                            req.result = d.len() as u32;
                            self.bytes += r.len as u64;
                        }
                        None => req.status = cd::ERROR,
                    }
                }
                None => req.status = cd::ERROR,
            }
        }
    }

    pub fn status(&self, ch: u32) -> i32 {
        self.ch.get(ch as usize).map(|c| c.status).unwrap_or(cd::ERROR)
    }

    pub fn result(&self, ch: u32) -> u32 {
        self.ch.get(ch as usize).map(|c| c.result).unwrap_or(0)
    }
}
