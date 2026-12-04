//! Bay A: the console's disc drive, backed by the host's real optical drive.
//!
//! A background thread watches the drive (once a second) and works out what
//! is in it: nothing, an audio CD (track list from the TOC), a Tandem game
//! disc (ISO 9660 with `TANDEM.TOML`), a DVD-Video disc (`VIDEO_TS`) or some
//! other data disc.
//!
//! Sources, in order of preference:
//!   `--bay-a PATH`   a device (/dev/sr0), a disc image (.iso), or a folder
//!                    standing in for a disc: WAV files make an audio CD; a
//!                    folder with TANDEM.TOML or VIDEO_TS is a data disc.
//!   /dev/sr0 .. /dev/sr3, then /dev/cdrom, rescanned for hot-plugged drives
//!   (USB drives show up here too).
//!
//! The virtual tray: without a drive to swap discs in by hand (or to use
//! discs you only have as images), the quick menu's Bay A page opens the
//! tray and inserts any disc from the shelf: the folders and .iso images in
//! `TANDEM_SHELF` (or `<data dir>/discs`), then the discs bundled with the
//! app (`TANDEM_SHELF_BUILTIN`, set by the AppImage). It spins up like a real drive. Its
//! "Use the disc drive" item hands Bay A back to the real drive.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Deserialize;

/// CD audio: 75 sectors a second, 2352 bytes (588 stereo 16-bit frames) each.
pub const SECTOR_FRAMES: u32 = 588;
pub const SECTORS_PER_SEC: u32 = 75;

#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    pub number: u8,
    pub start: u32,
    pub sectors: u32,
    pub audio: bool,
}

impl Track {
    pub fn seconds(&self) -> f32 {
        self.sectors as f32 / SECTORS_PER_SEC as f32
    }
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct GameManifest {
    pub title: String,
    pub id: String,
    pub publisher: String,
    pub year: u16,
    pub version: String,
    /// The game's WebAssembly module on the disc.
    pub entry: String,
    /// "disc", "store" or "both" (a disc that can be installed to the HDD).
    pub flag: String,
    pub genre: String,
    pub blurb: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Disc {
    Audio { tracks: Vec<Track> },
    Game { label: String, manifest: GameManifest },
    DvdVideo { label: String },
    Data { label: String },
}

#[derive(Clone, Debug, PartialEq)]
pub enum BayA {
    /// No drive found on the host.
    NoDrive,
    /// The drive exists but cannot be opened (permissions).
    NoAccess(String),
    Empty,
    TrayOpen,
    /// Spinning up and reading the disc.
    Reading,
    Loaded(Disc),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    Device(PathBuf),
    Image(PathBuf),
    Folder(PathBuf),
}

pub struct Drive {
    shared: Arc<Mutex<(u64, BayA, Option<Source>)>>,
    tray: Arc<Mutex<(u64, Tray)>>,
    fixed: Option<PathBuf>,
}

/// What the virtual tray holds.
#[derive(Clone, Debug, PartialEq)]
pub enum Tray {
    /// The real drive (or --bay-a).
    Auto,
    Open,
    Disc(PathBuf),
}

/// A disc on the shelf: what it is, and where.
#[derive(Clone, Debug)]
pub struct ShelfDisc {
    pub label: String,
    pub kind: String,
    pub path: PathBuf,
}

impl Drive {
    /// Start watching. `fixed` comes from --bay-a.
    pub fn start(fixed: Option<PathBuf>) -> Drive {
        let shared = Arc::new(Mutex::new((0u64, BayA::Reading, None)));
        let tray = Arc::new(Mutex::new((0u64, Tray::Auto)));
        let (s, t, f) = (shared.clone(), tray.clone(), fixed.clone());
        std::thread::Builder::new()
            .name("bay-a".into())
            .spawn(move || watch(f, s, t))
            .expect("bay A thread");
        Drive { shared, tray, fixed }
    }

    /// A drive that never reports a disc until the virtual tray is used
    /// (for tests).
    pub fn none() -> Drive {
        let shared = Arc::new(Mutex::new((1, BayA::NoDrive, None)));
        let tray = Arc::new(Mutex::new((0u64, Tray::Auto)));
        let (s, t) = (shared.clone(), tray.clone());
        std::thread::Builder::new()
            .name("bay-a".into())
            .spawn(move || watch_virtual_only(s, t))
            .expect("bay A thread");
        Drive { shared, tray, fixed: None }
    }

    pub fn set_tray(&self, t: Tray) {
        let mut g = self.tray.lock().unwrap();
        g.0 += 1;
        g.1 = t;
    }

    pub fn tray(&self) -> Tray {
        self.tray.lock().unwrap().1.clone()
    }

    /// Whether a real drive (or --bay-a) is there to go back to.
    pub fn has_real(&self) -> bool {
        self.fixed.is_some() || find_device().is_some()
    }

    /// The discs on the shelf.
    pub fn shelf(&self) -> Vec<ShelfDisc> {
        // the user's shelf, then the discs that come with the app
        let user = std::env::var_os("TANDEM_SHELF").map(PathBuf::from).or_else(|| crate::config::data_dir().map(|d| d.join("discs")));
        let builtin = std::env::var_os("TANDEM_SHELF_BUILTIN").map(PathBuf::from);
        let mut paths: Vec<PathBuf> = Vec::new();
        for (k, d) in [user, builtin].iter().enumerate() {
            let Some(d) = d else { continue };
            if k == 0 {
                let _ = std::fs::create_dir_all(d);
            }
            if let Ok(rd) = std::fs::read_dir(d) {
                let mut found: Vec<PathBuf> =
                    rd.flatten().map(|e| e.path()).filter(|p| p.is_dir() || p.extension().is_some_and(|x| x.eq_ignore_ascii_case("iso"))).collect();
                found.sort();
                paths.extend(found);
            }
        }
        if let Some(f) = &self.fixed {
            if !f.starts_with("/dev") && !paths.contains(f) {
                paths.push(f.clone());
            }
        }
        paths
            .into_iter()
            .filter_map(|p| {
                let (label, kind) = match probe(&source_for(&p), None) {
                    BayA::Loaded(Disc::Game { manifest, .. }) => (manifest.title, "Game disc".to_string()),
                    BayA::Loaded(Disc::Audio { tracks }) => (shelf_name(&p), format!("Audio CD · {} tracks", tracks.len())),
                    BayA::Loaded(Disc::DvdVideo { label }) => (label, "DVD Video".to_string()),
                    BayA::Loaded(Disc::Data { label }) if p.is_file() => (label, "Data disc".to_string()),
                    _ => return None,
                };
                Some(ShelfDisc { label, kind, path: p })
            })
            .collect()
    }

    /// Current state with a counter that changes whenever it does.
    pub fn state(&self) -> (u64, BayA, Option<Source>) {
        self.shared.lock().unwrap().clone()
    }
}

fn source_for(path: &Path) -> Source {
    if path.is_dir() {
        Source::Folder(path.to_path_buf())
    } else if path.starts_with("/dev") {
        Source::Device(path.to_path_buf())
    } else {
        Source::Image(path.to_path_buf())
    }
}

fn find_device() -> Option<PathBuf> {
    (0..4)
        .map(|i| PathBuf::from(format!("/dev/sr{i}")))
        .chain(std::iter::once(PathBuf::from("/dev/cdrom")))
        .find(|p| p.exists())
}

/// What a disc image or folder is, read straight away (for tests).
pub fn probe_path(p: &Path) -> (BayA, Source) {
    let s = source_for(p);
    (probe(&s, None), s)
}

fn shelf_name(p: &Path) -> String {
    p.file_stem().map(|n| n.to_string_lossy().replace(['_', '-'], " ")).unwrap_or_default()
}

fn watch(fixed: Option<PathBuf>, shared: Arc<Mutex<(u64, BayA, Option<Source>)>>, tray: Arc<Mutex<(u64, Tray)>>) {
    run_watch(shared, tray, move |last| {
        let src = fixed.as_deref().map(source_for).or_else(|| find_device().map(Source::Device));
        let state = match &src {
            None => BayA::NoDrive,
            Some(s) => probe(s, last),
        };
        (state, src)
    })
}

fn watch_virtual_only(shared: Arc<Mutex<(u64, BayA, Option<Source>)>>, tray: Arc<Mutex<(u64, Tray)>>) {
    run_watch(shared, tray, |_| (BayA::NoDrive, None))
}

/// Polls the real drive about once a second; the virtual tray answers
/// within a quarter second, with a spin-up while a disc is "read".
fn run_watch(shared: Arc<Mutex<(u64, BayA, Option<Source>)>>, tray: Arc<Mutex<(u64, Tray)>>, mut real: impl FnMut(Option<&BayA>) -> (BayA, Option<Source>)) {
    let mut last: Option<(BayA, Option<Source>)> = None;
    let mut seen = u64::MAX;
    let mut tick = 0u32;
    let mut spin_until: Option<std::time::Instant> = None;
    loop {
        let (gen, t) = tray.lock().unwrap().clone();
        let changed = gen != seen;
        seen = gen;
        if changed {
            spin_until = matches!(t, Tray::Disc(_)).then(|| std::time::Instant::now() + Duration::from_millis(1400));
        }
        let spinning = spin_until.is_some_and(|u| std::time::Instant::now() < u);
        let next = match &t {
            Tray::Auto if changed || tick % 4 == 0 => Some(real(if changed { None } else { last.as_ref().map(|l| &l.0) })),
            Tray::Auto => None,
            Tray::Open => Some((BayA::TrayOpen, None)),
            Tray::Disc(_) if spinning => Some((BayA::Reading, None)),
            Tray::Disc(p) => {
                let s = source_for(p);
                let reuse = !changed && matches!(last.as_ref(), Some((BayA::Loaded(_), Some(ls))) if *ls == s);
                Some(if reuse { last.clone().unwrap() } else { (probe(&s, None), Some(s)) })
            }
        };
        if let Some((state, src)) = next {
            if last.as_ref().map(|l| (&l.0, &l.1)) != Some((&state, &src)) {
                let mut g = shared.lock().unwrap();
                g.0 += 1;
                g.1 = state.clone();
                g.2 = src.clone();
                last = Some((state, src));
            }
        }
        tick = tick.wrapping_add(1);
        std::thread::sleep(Duration::from_millis(250));
    }
}

fn probe(src: &Source, previous: Option<&BayA>) -> BayA {
    match src {
        Source::Device(p) => probe_device(p, previous),
        Source::Image(p) => match File::open(p) {
            Ok(f) => BayA::Loaded(read_data_disc(&|lba, buf| f.read_exact_at(buf, lba as u64 * 2048).is_ok())),
            Err(e) => BayA::NoAccess(e.to_string()),
        },
        Source::Folder(p) => BayA::Loaded(probe_folder(p)),
    }
}

// --------------------------------------------------------------------------
// Linux CD-ROM ioctls
// --------------------------------------------------------------------------

const CDROMREADTOCHDR: libc::c_ulong = 0x5305;
const CDROMREADTOCENTRY: libc::c_ulong = 0x5306;
const CDROMREADAUDIO: libc::c_ulong = 0x530e;
const CDROM_DRIVE_STATUS: libc::c_ulong = 0x5326;
const CDROM_DISC_STATUS: libc::c_ulong = 0x5327;
const CDSL_CURRENT: libc::c_ulong = i32::MAX as libc::c_ulong;
const CDROM_LBA: u8 = 0x01;
const CDROM_LEADOUT: u8 = 0xAA;

#[repr(C)]
#[derive(Default)]
struct TocHeader {
    first: u8,
    last: u8,
}

#[repr(C)]
#[derive(Default)]
struct TocEntry {
    track: u8,
    adr_ctrl: u8,
    format: u8,
    lba: i32,
    datamode: u8,
}

#[repr(C)]
struct ReadAudio {
    lba: i32,
    format: u8,
    nframes: i32,
    buf: *mut u8,
}

fn open_device(p: &Path) -> std::io::Result<File> {
    std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK).open(p)
}

fn probe_device(p: &Path, previous: Option<&BayA>) -> BayA {
    let f = match open_device(p) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            return BayA::NoAccess(format!("No permission to read {}", p.display()))
        }
        Err(_) => return BayA::NoDrive,
    };
    let fd = f.as_raw_fd();
    // SAFETY: plain ioctls on an open CD-ROM device with integer arguments.
    let drive = unsafe { libc::ioctl(fd, CDROM_DRIVE_STATUS as _, CDSL_CURRENT) };
    match drive {
        1 => return BayA::Empty,
        2 => return BayA::TrayOpen,
        3 => return BayA::Reading,
        _ => {}
    }
    // Same disc as before? Don't re-read it every second.
    if let Some(BayA::Loaded(_)) = previous {
        return previous.unwrap().clone();
    }
    let disc = unsafe { libc::ioctl(fd, CDROM_DISC_STATUS as _, 0) };
    if disc == 1 {
        return BayA::Empty;
    }
    let tracks = read_toc(&f).unwrap_or_default();
    if !tracks.is_empty() && tracks.iter().all(|t| t.audio) {
        return BayA::Loaded(Disc::Audio { tracks });
    }
    // Data (or mixed-mode: the data session is what a console boots from).
    let data = File::open(p).ok();
    match data {
        Some(df) => BayA::Loaded(read_data_disc(&|lba, buf| df.read_exact_at(buf, lba as u64 * 2048).is_ok())),
        None => BayA::Reading,
    }
}

fn read_toc(f: &File) -> Option<Vec<Track>> {
    let fd = f.as_raw_fd();
    let mut hdr = TocHeader::default();
    // SAFETY: the kernel fills a cdrom_tochdr we own.
    if unsafe { libc::ioctl(fd, CDROMREADTOCHDR as _, &mut hdr as *mut TocHeader) } != 0 {
        return None;
    }
    let mut starts = Vec::new();
    for n in hdr.first..=hdr.last {
        let mut e = TocEntry { track: n, format: CDROM_LBA, ..Default::default() };
        // SAFETY: as above, a cdrom_tocentry we own.
        if unsafe { libc::ioctl(fd, CDROMREADTOCENTRY as _, &mut e as *mut TocEntry) } != 0 {
            return None;
        }
        starts.push((n, e.lba.max(0) as u32, e.adr_ctrl & 0x04 == 0));
    }
    let mut lead = TocEntry { track: CDROM_LEADOUT, format: CDROM_LBA, ..Default::default() };
    // SAFETY: as above.
    if unsafe { libc::ioctl(fd, CDROMREADTOCENTRY as _, &mut lead as *mut TocEntry) } != 0 {
        return None;
    }
    let ends: Vec<u32> = starts.iter().skip(1).map(|s| s.1).chain(std::iter::once(lead.lba.max(0) as u32)).collect();
    Some(
        starts
            .iter()
            .zip(ends)
            .map(|(&(number, start, audio), end)| Track { number, start, sectors: end.saturating_sub(start), audio })
            .collect(),
    )
}

/// Read CD audio sectors from a real drive: `n` sectors from `lba`, as
/// interleaved little-endian 16-bit stereo.
pub fn read_audio_sectors(f: &File, lba: u32, n: u32, out: &mut Vec<i16>) -> bool {
    let mut buf = vec![0u8; n as usize * 2352];
    let mut ra = ReadAudio { lba: lba as i32, format: CDROM_LBA, nframes: n as i32, buf: buf.as_mut_ptr() };
    // SAFETY: buf holds n * 2352 bytes and outlives the call.
    if unsafe { libc::ioctl(f.as_raw_fd(), CDROMREADAUDIO as _, &mut ra as *mut ReadAudio) } != 0 {
        return false;
    }
    out.extend(buf.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])));
    true
}

pub fn open_for_audio(p: &Path) -> std::io::Result<File> {
    open_device(p)
}

// --------------------------------------------------------------------------
// ISO 9660
// --------------------------------------------------------------------------

/// A file or directory found on an ISO 9660 disc.
#[derive(Clone, Debug)]
pub struct IsoEntry {
    pub name: String,
    pub lba: u32,
    pub size: u32,
    pub dir: bool,
}

/// Read a directory's entries. `read(lba, buf)` reads 2048-byte sectors.
pub fn iso_dir(read: &dyn Fn(u32, &mut [u8]) -> bool, lba: u32, size: u32) -> Vec<IsoEntry> {
    let mut out = Vec::new();
    let sectors = size.div_ceil(2048).min(64);
    let mut buf = vec![0u8; sectors as usize * 2048];
    if !read(lba, &mut buf) {
        return out;
    }
    let mut i = 0usize;
    while i < buf.len() {
        let len = buf[i] as usize;
        if len == 0 {
            // records don't cross sectors: skip to the next one
            i = (i / 2048 + 1) * 2048;
            continue;
        }
        if i + len > buf.len() || len < 34 {
            break;
        }
        let r = &buf[i..i + len];
        let lba = u32::from_le_bytes([r[2], r[3], r[4], r[5]]);
        let size = u32::from_le_bytes([r[10], r[11], r[12], r[13]]);
        let dir = r[25] & 0x02 != 0;
        let nlen = r[32] as usize;
        let raw = &r[33..33 + nlen.min(len - 33)];
        if !(nlen == 1 && (raw[0] == 0 || raw[0] == 1)) {
            let name = String::from_utf8_lossy(raw).to_string();
            let name = name.split(';').next().unwrap_or("").trim_end_matches('.').to_string();
            out.push(IsoEntry { name, lba, size, dir });
        }
        i += len;
    }
    out
}

/// The root directory and volume label from the primary volume descriptor.
pub fn iso_root(read: &dyn Fn(u32, &mut [u8]) -> bool) -> Option<(String, u32, u32)> {
    let mut pvd = vec![0u8; 2048];
    if !read(16, &mut pvd) || &pvd[1..6] != b"CD001" {
        return None;
    }
    let label = String::from_utf8_lossy(&pvd[40..72]).trim().to_string();
    let root = &pvd[156..190];
    let lba = u32::from_le_bytes([root[2], root[3], root[4], root[5]]);
    let size = u32::from_le_bytes([root[10], root[11], root[12], root[13]]);
    Some((label, lba, size))
}

pub fn iso_read_file(read: &dyn Fn(u32, &mut [u8]) -> bool, e: &IsoEntry, limit: usize) -> Option<Vec<u8>> {
    let size = (e.size as usize).min(limit);
    let mut buf = vec![0u8; size.div_ceil(2048) * 2048];
    if !read(e.lba, &mut buf) {
        return None;
    }
    buf.truncate(size);
    Some(buf)
}

fn read_data_disc(read: &dyn Fn(u32, &mut [u8]) -> bool) -> Disc {
    let Some((label, lba, size)) = iso_root(read) else {
        return Disc::Data { label: "Unknown disc".into() };
    };
    let root = iso_dir(read, lba, size);
    let find = |n: &str| root.iter().find(|e| e.name.eq_ignore_ascii_case(n));
    if let Some(e) = find("TANDEM.TOML").filter(|e| !e.dir) {
        let text = iso_read_file(read, e, 64 * 1024).map(|b| String::from_utf8_lossy(&b).to_string()).unwrap_or_default();
        let mut manifest: GameManifest = toml::from_str(&text).unwrap_or_default();
        if manifest.title.is_empty() {
            manifest.title = label.clone();
        }
        return Disc::Game { label, manifest };
    }
    if find("VIDEO_TS").is_some_and(|e| e.dir) {
        return Disc::DvdVideo { label };
    }
    Disc::Data { label }
}

// --------------------------------------------------------------------------
// Folders standing in for discs
// --------------------------------------------------------------------------

pub fn folder_wavs(p: &Path) -> Vec<PathBuf> {
    let mut wavs: Vec<PathBuf> = std::fs::read_dir(p)
        .map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("wav"))).collect())
        .unwrap_or_default();
    wavs.sort();
    wavs
}

fn probe_folder(p: &Path) -> Disc {
    let label = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    if let Ok(text) = std::fs::read_to_string(p.join("TANDEM.TOML")).or_else(|_| std::fs::read_to_string(p.join("tandem.toml"))) {
        let mut manifest: GameManifest = toml::from_str(&text).unwrap_or_default();
        if manifest.title.is_empty() {
            manifest.title = label.clone();
        }
        return Disc::Game { label, manifest };
    }
    if p.join("VIDEO_TS").is_dir() {
        return Disc::DvdVideo { label };
    }
    let wavs = folder_wavs(p);
    if !wavs.is_empty() {
        // Lay the tracks out as on a CD: 2-second pregap, then back to back.
        let mut lba = 150u32;
        let tracks = wavs
            .iter()
            .enumerate()
            .map(|(i, w)| {
                let frames = hound::WavReader::open(w).map(|r| {
                    let spec = r.spec();
                    (r.duration() as u64 * 44_100 / spec.sample_rate.max(1) as u64) as u32
                }).unwrap_or(0);
                let sectors = frames.div_ceil(SECTOR_FRAMES);
                let t = Track { number: i as u8 + 1, start: lba, sectors, audio: true };
                lba += sectors;
                t
            })
            .collect();
        return Disc::Audio { tracks };
    }
    Disc::Data { label }
}

/// Read a whole ISO 9660 file from any source into memory (small files only).
#[allow(dead_code)]
pub fn read_source_file(src: &Source, name: &str) -> Option<Vec<u8>> {
    match src {
        Source::Folder(p) => std::fs::read(p.join(name)).ok(),
        Source::Image(p) | Source::Device(p) => {
            let mut f = File::open(p).ok()?;
            let read = move |lba: u32, buf: &mut [u8]| {
                f.seek(SeekFrom::Start(lba as u64 * 2048)).is_ok() && f.read_exact(buf).is_ok()
            };
            let cell = std::cell::RefCell::new(read);
            let r = |lba: u32, buf: &mut [u8]| (cell.borrow_mut())(lba, buf);
            let (_, lba, size) = iso_root(&r)?;
            let e = iso_dir(&r, lba, size).into_iter().find(|e| e.name.eq_ignore_ascii_case(name))?;
            iso_read_file(&r, &e, 256 * 1024 * 1024)
        }
    }
}
