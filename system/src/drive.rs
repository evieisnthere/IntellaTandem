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
//! tray and inserts any disc from the shelf. The shelf is every disc found
//! (searching subfolders) in `TANDEM_SHELF` (or `<data dir>/discs`), in
//! `~/Documents/Discs` (`TANDEM_LIBRARY` overrides), then the discs bundled
//! with the app (`TANDEM_SHELF_BUILTIN`, set by the AppImage). A disc is an
//! .iso image, a .cue sheet (with its .bin, or a single FLAC/WAV), or a
//! folder: a game (TANDEM.TOML), a DVD (VIDEO_TS) or an album of music files.
//! It spins up like a real drive. Its "Use the disc drive" item hands Bay A
//! back to the real drive.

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
    /// What it is, for people: "Audio CD · 12 tracks".
    pub kind: String,
    pub class: DiscClass,
    pub path: PathBuf,
    /// The album artist, or a game's publisher.
    pub artist: Option<String>,
    /// Where its cover art can be found.
    pub cover: Option<Cover>,
    /// Which shelf folder it came from ("Library", "Discs", "Built in").
    pub shelf: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiscClass {
    Game,
    Audio,
    Video,
    Data,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Cover {
    /// An image file.
    File(PathBuf),
    /// Embedded in a music file's tags.
    Embedded(PathBuf),
}

/// An audio disc's cover: an image beside its files, else art embedded in
/// the first track.
pub fn audio_cover(src: &Source) -> Option<Cover> {
    let dir = match src {
        Source::Folder(p) => p.clone(),
        Source::Image(p) => p.parent()?.to_path_buf(),
        Source::Device(_) => return None,
    };
    if let Some(c) = crate::music::folder_cover(&dir) {
        return Some(Cover::File(c));
    }
    let first = match src {
        Source::Folder(p) => crate::music::folder_tracks(p).into_iter().next(),
        Source::Image(p) => crate::cue::load(p).and_then(|c| c.tracks.first().map(|t| t.file.clone())).filter(|f| crate::music::is_music(f)),
        _ => None,
    }?;
    crate::music::embedded_cover(&first).is_some().then_some(Cover::Embedded(first))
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
        let mut out = shelf_scan();
        if let Some(f) = &self.fixed {
            if !f.starts_with("/dev") && !out.iter().any(|d| &d.path == f) {
                out.extend(shelf_entry(f, "Bay A"));
            }
        }
        out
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

/// The folders the shelf is filled from, with the name each goes by.
pub fn shelf_dirs() -> Vec<(PathBuf, &'static str)> {
    let mut v = Vec::new();
    if let Some(d) = std::env::var_os("TANDEM_SHELF").map(PathBuf::from).or_else(|| crate::config::data_dir().map(|d| d.join("discs"))) {
        let _ = std::fs::create_dir_all(&d);
        v.push((d, "Discs"));
    }
    let library = match std::env::var_os("TANDEM_LIBRARY") {
        Some(l) if l.is_empty() => None,
        Some(l) => Some(PathBuf::from(l)),
        None => dirs::document_dir().or_else(|| dirs::home_dir().map(|h| h.join("Documents"))).map(|d| d.join("Discs")),
    };
    if let Some(l) = library {
        v.push((l, "Library"));
    }
    if let Some(b) = std::env::var_os("TANDEM_SHELF_BUILTIN").map(PathBuf::from) {
        v.push((b, "Built in"));
    }
    v
}

/// Where the discs are inside a shelf folder: images and cue sheets, and
/// folders that are discs; other folders are searched (a few levels deep).
fn find_discs(dir: &Path, depth: u32, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| !p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.'))).collect();
    entries.sort_by_key(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()));
    for p in &entries {
        if p.is_dir() {
            if is_disc_folder(p) {
                out.push(p.clone());
            } else if depth > 0 {
                find_discs(p, depth - 1, out);
            }
        } else if has_ext(p, &["iso"]) {
            out.push(p.clone());
        } else if has_ext(p, &["cue"]) {
            // a .cue beside an image of the same disc: the image is the disc
            let stem = p.with_extension("iso");
            if !stem.exists() {
                out.push(p.clone());
            }
        } else if has_ext(p, &["bin"]) && !entries.iter().any(|q| has_ext(q, &["cue"])) {
            // a .bin with no .cue: its sheet may have lost its extension,
            // or there may be none at all (see cue::load)
            out.push(p.clone());
        }
    }
}

fn has_ext(p: &Path, exts: &[&str]) -> bool {
    p.extension().is_some_and(|x| exts.iter().any(|e| x.eq_ignore_ascii_case(e)))
}

/// A folder that is itself a disc (rather than a folder of discs).
fn is_disc_folder(p: &Path) -> bool {
    if p.join("TANDEM.TOML").exists() || p.join("tandem.toml").exists() || p.join("VIDEO_TS").is_dir() {
        return true;
    }
    // an album: music files and no cue sheet (a cue sheet makes it a disc image)
    let Ok(rd) = std::fs::read_dir(p) else { return false };
    let mut music = false;
    for e in rd.flatten() {
        let q = e.path();
        if has_ext(&q, &["cue"]) {
            return false;
        }
        music |= crate::music::is_music(&q);
    }
    music
}

type ShelfCache = std::collections::HashMap<PathBuf, (std::time::SystemTime, Option<ShelfDisc>)>;
static SHELF_CACHE: Mutex<Option<ShelfCache>> = Mutex::new(None);

fn stamp(p: &Path) -> std::time::SystemTime {
    std::fs::metadata(p).and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH)
}

/// Every disc on the shelves. Discs are probed once and remembered until
/// they change, so a big library opens quickly after the first look.
pub fn shelf_scan() -> Vec<ShelfDisc> {
    let mut out = Vec::new();
    for (dir, name) in shelf_dirs() {
        let mut paths = Vec::new();
        find_discs(&dir, 3, &mut paths);
        for p in paths {
            out.extend(shelf_entry(&p, name));
        }
    }
    out
}

fn shelf_entry(p: &Path, shelf: &'static str) -> Option<ShelfDisc> {
    let t = stamp(p);
    if let Some((when, d)) = SHELF_CACHE.lock().unwrap().get_or_insert_with(Default::default).get(p) {
        if *when == t {
            return d.clone().map(|mut d| {
                d.shelf = shelf;
                d
            });
        }
    }
    let d = describe(p, shelf);
    SHELF_CACHE.lock().unwrap().get_or_insert_with(Default::default).insert(p.to_path_buf(), (t, d.clone()));
    d
}

/// Look at a disc for the shelf: what it is, its name and its cover.
fn describe(p: &Path, shelf: &'static str) -> Option<ShelfDisc> {
    let src = source_for(p);
    let mk = |label: String, kind: String, class: DiscClass, artist: Option<String>, cover: Option<Cover>| {
        Some(ShelfDisc { label, kind, class, path: p.to_path_buf(), artist, cover, shelf })
    };
    let image_cover = |dir: &Path| crate::music::folder_cover(dir).map(Cover::File);
    match probe(&src, None) {
        BayA::Loaded(Disc::Game { manifest, .. }) => {
            let cover = if p.is_dir() { ["COVER.PNG", "cover.png", "ICON.PNG", "icon.png"].iter().map(|n| p.join(n)).find(|q| q.exists()).map(Cover::File) } else { None };
            let artist = (!manifest.publisher.is_empty()).then(|| manifest.publisher.clone());
            mk(manifest.title, "Game disc".into(), DiscClass::Game, artist, cover)
        }
        BayA::Loaded(Disc::Audio { tracks }) => {
            let n = tracks.len();
            let mut info = album_info(&src);
            let mut cover = audio_cover(&src);
            // named online before? (see cdinfo)
            if info.album.is_none() || cover.is_none() {
                if let Some((f, jpg)) = crate::cdinfo::id_for(&src, &tracks).and_then(|id| crate::cdinfo::cached(&id)) {
                    if info.album.is_none() {
                        info.album = Some(f.album);
                        info.artist = info.artist.or(Some(f.artist));
                    }
                    cover = cover.or(jpg.map(Cover::File));
                }
            }
            let label = info.album.clone().unwrap_or_else(|| shelf_name(p));
            mk(label, format!("Audio CD · {n} tracks"), DiscClass::Audio, info.artist, cover)
        }
        BayA::Loaded(Disc::DvdVideo { label }) => {
            let cover = if p.is_dir() { image_cover(p) } else { None };
            let label = if label.is_empty() || label.chars().all(|c| c.is_ascii_uppercase() || c == '_' || c.is_ascii_digit()) && p.file_stem().is_some() { shelf_name(p) } else { label };
            mk(label, "DVD Video".into(), DiscClass::Video, None, cover)
        }
        BayA::Loaded(Disc::Data { label }) if !p.is_dir() => {
            let label = if label.is_empty() || label == "Unknown disc" { shelf_name(p) } else { label };
            mk(label, "Data disc".into(), DiscClass::Data, None, None)
        }
        _ => None,
    }
}

/// What an audio disc's own files say about it: album, artist and track
/// titles (from tags, or a cue sheet's TITLE/PERFORMER lines).
#[derive(Clone, Debug, Default)]
pub struct AlbumInfo {
    pub album: Option<String>,
    pub artist: Option<String>,
    pub titles: Vec<String>,
}

pub fn album_info(src: &Source) -> AlbumInfo {
    let mut info = AlbumInfo::default();
    match src {
        Source::Folder(p) => {
            for f in crate::music::folder_tracks(p) {
                let t = crate::music::tags(&f);
                if info.album.is_none() {
                    info.album = t.album.clone();
                }
                if info.artist.is_none() {
                    info.artist = t.album_artist.clone().or(t.artist.clone());
                }
                info.titles.push(t.title.unwrap_or_else(|| shelf_name(&f).trim_start_matches(|c: char| c.is_ascii_digit() || c == ' ' || c == '.').to_string()));
            }
        }
        Source::Image(p) if crate::cue::is_cd_image(p) => {
            if let Some(c) = crate::cue::load(p) {
                info.album = c.title.clone();
                info.artist = c.performer.clone();
                info.titles = c.tracks.iter().filter(|t| t.audio).map(|t| t.title.clone().unwrap_or_default()).collect();
                // a single-file rip: the tags may say more than the sheet
                if info.album.is_none() {
                    if let Some(t) = c.tracks.first().filter(|t| crate::music::is_music(&t.file)) {
                        let tags = crate::music::tags(&t.file);
                        info.album = tags.album;
                        info.artist = info.artist.or(tags.album_artist).or(tags.artist);
                    }
                }
            }
        }
        _ => {}
    }
    if info.titles.iter().all(|t| t.is_empty()) {
        info.titles.clear();
    }
    info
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
        Source::Image(p) => {
            if crate::cue::is_cd_image(p) {
                let Some(cue) = crate::cue::load(p) else { return BayA::NoAccess("Unreadable cue sheet".into()) };
                if !cue.tracks.is_empty() && cue.tracks.iter().all(|t| t.audio) {
                    let tracks = cue.tracks.iter().map(|t| Track { number: t.number, start: t.lba, sectors: t.sectors, audio: true }).collect();
                    return BayA::Loaded(Disc::Audio { tracks });
                }
            }
            match crate::cue::SectorReader::open(p) {
                Ok(r) => BayA::Loaded(read_data_disc(&|lba, buf| r.read(lba, buf))),
                Err(e) => BayA::NoAccess(e.to_string()),
            }
        }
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
    let files = crate::music::folder_tracks(p);
    if !files.is_empty() {
        // Lay the tracks out as on a CD: 2-second pregap, then back to back.
        let mut lba = 150u32;
        let tracks = files
            .iter()
            .enumerate()
            .map(|(i, f)| {
                let frames = track_frames(f);
                let sectors = (frames as u32).div_ceil(SECTOR_FRAMES);
                let t = Track { number: i as u8 + 1, start: lba, sectors, audio: true };
                lba += sectors;
                t
            })
            .collect();
        return Disc::Audio { tracks };
    }
    Disc::Data { label }
}

/// A music file's length in 44.1 kHz frames: from its header, or by
/// decoding it when the header doesn't say (some MP3s).
fn track_frames(f: &Path) -> u64 {
    if has_ext(f, &["wav"]) {
        if let Ok(r) = hound::WavReader::open(f) {
            return r.duration() as u64 * 44_100 / r.spec().sample_rate.max(1) as u64;
        }
    }
    crate::music::tags(f).frames.unwrap_or_else(|| crate::music::decode(f).map(|d| d.len() as u64).unwrap_or(0))
}

/// Read a whole ISO 9660 file from any source into memory (small files only).
#[allow(dead_code)]
pub fn read_source_file(src: &Source, name: &str) -> Option<Vec<u8>> {
    match src {
        Source::Folder(p) => std::fs::read(p.join(name)).ok(),
        Source::Image(p) if crate::cue::is_cd_image(p) => {
            let r = crate::cue::SectorReader::open(p).ok()?;
            let read = |lba: u32, buf: &mut [u8]| r.read(lba, buf);
            let (_, lba, size) = iso_root(&read)?;
            let e = iso_dir(&read, lba, size).into_iter().find(|e| e.name.eq_ignore_ascii_case(name))?;
            iso_read_file(&read, &e, 256 * 1024 * 1024)
        }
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
