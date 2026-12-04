//! The Intella Store's plumbing: catalogues from store repositories,
//! downloads paced to the console's connection, and the games installed on
//! the drive in Bay B.
//!
//! A store repository is a GitHub repository (`owner/name`, read from its
//! `store/` folder on the default branch) or, for developers, a local folder
//! (an absolute path, `~/...` or `file://...`) holding `index.toml` itself or
//! in a `store/` folder. `tandem-sdk package` and `tandem-sdk index` make one.
//!
//! Installed games live in the host's data folder under `bay-b/hdd/games/ID`
//! or `bay-b/netcache/games/ID`: the package unpacked (a disc folder) plus
//! `store.toml`, the catalogue entry it came from. Only the drive of the
//! module fitted in Bay B can be seen.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tiny_skia::Pixmap;

use crate::config::{BayB, Console};
use crate::runtime::conduit::Medium;

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Entry {
    pub id: String,
    pub title: String,
    pub publisher: String,
    pub year: u32,
    pub version: String,
    pub genre: String,
    pub blurb: String,
    /// "disc", "store" or "both".
    pub flag: String,
    /// Path relative to the store folder, or a full URL.
    pub package: String,
    pub size: u64,
    pub installed_size: u64,
    pub checksum: String,
    pub art: String,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Index {
    game: Vec<Entry>,
}

/// Where a catalogue's relative paths resolve.
#[derive(Clone, Debug)]
pub enum Base {
    Url(String),
    Dir(PathBuf),
}

impl Base {
    fn for_repo(repo: &str) -> Base {
        let r = repo.trim();
        let local = r.strip_prefix("file://").map(PathBuf::from).or_else(|| {
            if let Some(rest) = r.strip_prefix("~/") {
                dirs::home_dir().map(|h| h.join(rest))
            } else if r.starts_with('/') {
                Some(PathBuf::from(r))
            } else {
                None
            }
        });
        match local {
            Some(p) if p.join("index.toml").exists() => Base::Dir(p),
            Some(p) => Base::Dir(p.join("store")),
            None => Base::Url(format!("https://raw.githubusercontent.com/{}/HEAD/store", r.trim_matches('/'))),
        }
    }

    fn url(&self, rel: &str) -> String {
        match self {
            _ if rel.starts_with("http://") || rel.starts_with("https://") => rel.to_string(),
            Base::Url(u) => format!("{}/{}", u, rel),
            Base::Dir(d) => d.join(rel).to_string_lossy().into_owned(),
        }
    }

    /// Opens a file for streaming, with its length if known.
    fn open(&self, rel: &str) -> Result<(Box<dyn Read + Send>, Option<u64>), String> {
        let target = self.url(rel);
        if target.starts_with("http://") || target.starts_with("https://") {
            let resp = agent().get(&target).call().map_err(|e| net_error(&e))?;
            let len = resp.headers().get("content-length").and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok());
            Ok((Box::new(resp.into_body().into_reader()), len))
        } else {
            if rel.contains("..") {
                return Err("bad path in catalogue".into());
            }
            let f = std::fs::File::open(&target).map_err(|e| format!("{}: {}", target, e))?;
            let len = f.metadata().ok().map(|m| m.len());
            Ok((Box::new(f), len))
        }
    }

    fn fetch(&self, rel: &str, limit: u64) -> Result<Vec<u8>, String> {
        let (mut r, _) = self.open(rel)?;
        let mut out = Vec::new();
        r.by_ref().take(limit).read_to_end(&mut out).map_err(|e| e.to_string())?;
        Ok(out)
    }
}

fn agent() -> ureq::Agent {
    let tls = ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build();
    ureq::Agent::config_builder()
        .tls_config(tls)
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_body(Some(Duration::from_secs(60)))
        .user_agent("IntellaTandem/2.00")
        .build()
        .new_agent()
}

fn net_error(e: &ureq::Error) -> String {
    match e {
        ureq::Error::StatusCode(404) => "not found (is this a store repository?)".into(),
        ureq::Error::StatusCode(c) => format!("the server answered {}", c),
        other => {
            let s = other.to_string();
            if s.contains("dns") || s.contains("resolve") || s.contains("onnect") {
                "can't reach the server".into()
            } else {
                s
            }
        }
    }
}

/// A game the store offers.
pub struct Listing {
    pub entry: Entry,
    pub base: Base,
    pub repo: String,
    pub art: Option<Pixmap>,
}

pub enum CatState {
    Loading,
    Ready(Vec<Listing>),
    Failed(String),
}

/// The catalogues of every store repository, fetched in the background.
pub struct Catalogue {
    pub state: CatState,
    /// Repositories that couldn't be read, with the reason.
    pub problems: Vec<(String, String)>,
    rx: Option<Receiver<(Vec<Listing>, Vec<(String, String)>)>>,
}

impl Catalogue {
    pub fn load(repos: Vec<String>) -> Catalogue {
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let mut all = Vec::new();
            let mut problems = Vec::new();
            for repo in repos {
                let base = Base::for_repo(&repo);
                let index = base
                    .fetch("index.toml", 1 << 20)
                    .and_then(|b| toml::from_str::<Index>(&String::from_utf8_lossy(&b)).map_err(|e| format!("bad catalogue: {}", e)));
                match index {
                    Ok(ix) => {
                        for entry in ix.game {
                            if entry.id.is_empty() || all.iter().any(|l: &Listing| l.entry.id == entry.id) {
                                continue;
                            }
                            let art = (!entry.art.is_empty())
                                .then(|| base.fetch(&entry.art, 4 << 20).ok())
                                .flatten()
                                .and_then(|b| Pixmap::decode_png(&b).ok());
                            all.push(Listing { entry, base: base.clone(), repo: repo.clone(), art });
                        }
                    }
                    Err(e) => problems.push((repo, e)),
                }
            }
            let _ = tx.send((all, problems));
        });
        Catalogue { state: CatState::Loading, problems: Vec::new(), rx: Some(rx) }
    }

    pub fn tick(&mut self) {
        if let Some(rx) = &self.rx {
            if let Ok((all, problems)) = rx.try_recv() {
                self.state = if all.is_empty() && !problems.is_empty() {
                    CatState::Failed(problems[0].1.clone())
                } else {
                    CatState::Ready(all)
                };
                self.problems = problems;
                self.rx = None;
            }
        }
    }
}

// ---- the drive in Bay B

/// The install drive this console has, if any.
pub fn drive(console: &Console) -> Option<Medium> {
    match console.bay_b {
        BayB::Hdd => Some(Medium::Hdd),
        BayB::Network => Some(Medium::Cache),
        _ => None,
    }
}

pub fn drive_name(m: Medium) -> &'static str {
    match m {
        Medium::Hdd => "HDD module",
        Medium::Cache => "Network module drive",
        Medium::Disc => "disc",
    }
}

pub fn capacity(m: Medium) -> u64 {
    match m {
        Medium::Hdd => 20_000_000_000,
        Medium::Cache => 2_000_000_000,
        Medium::Disc => 0,
    }
}

fn games_dir(m: Medium) -> PathBuf {
    let base = crate::config::data_dir().unwrap_or_default().join("bay-b");
    base.join(if m == Medium::Hdd { "hdd" } else { "netcache" }).join("games")
}

#[derive(Clone)]
pub struct Installed {
    pub entry: Entry,
    pub dir: PathBuf,
    pub medium: Medium,
}

pub fn installed(console: &Console) -> Vec<Installed> {
    let Some(m) = drive(console) else { return Vec::new() };
    let mut out: Vec<Installed> = std::fs::read_dir(games_dir(m))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let dir = e.path();
            let text = std::fs::read_to_string(dir.join("store.toml")).ok()?;
            let entry: Entry = toml::from_str(&text).ok()?;
            Some(Installed { entry, dir, medium: m })
        })
        .collect();
    out.sort_by(|a, b| a.entry.title.cmp(&b.entry.title));
    out
}

pub fn used(console: &Console) -> u64 {
    installed(console).iter().map(|g| g.entry.installed_size.max(g.entry.size)).sum()
}

pub fn free(console: &Console) -> u64 {
    drive(console).map(|m| capacity(m).saturating_sub(used(console))).unwrap_or(0)
}

pub fn uninstall(g: &Installed) -> std::io::Result<()> {
    std::fs::remove_dir_all(&g.dir)
}

pub fn art_of(g: &Installed) -> Option<Pixmap> {
    Pixmap::load_png(g.dir.join("ART/ICON.PNG")).ok()
}

/// "1.9 MB", "640 MB", "1.2 GB"
pub fn size_text(b: u64) -> String {
    let mb = b as f64 / 1_000_000.0;
    if mb >= 1000.0 {
        format!("{:.1} GB", mb / 1000.0)
    } else if mb >= 10.0 {
        format!("{:.0} MB", mb)
    } else {
        format!("{:.1} MB", mb)
    }
}

/// "about 6 minutes"
pub fn time_text(secs: f64) -> String {
    if secs < 60.0 {
        format!("about {} seconds", (secs.ceil() as u32).max(1))
    } else if secs < 5400.0 {
        format!("about {} minutes", (secs / 60.0).round() as u32)
    } else {
        format!("about {:.1} hours", secs / 3600.0)
    }
}

// ---- downloads

#[derive(Clone, Debug, PartialEq)]
pub enum DlState {
    Downloading,
    Installing,
    Done,
    Failed(String),
}

enum Msg {
    Got(u64),
    Data(Vec<u8>),
    Failed(String),
    Installed,
}

/// One download. The bytes come as fast as the host can fetch them, but
/// progress (and the install) wait for the console's own connection speed.
pub struct Download {
    pub entry: Entry,
    pub state: DlState,
    medium: Medium,
    rx: Receiver<Msg>,
    tx: std::sync::mpsc::Sender<Msg>,
    real: u64,
    sim: f64,
    rate: f64,
    data: Option<Vec<u8>>,
    /// False while the size isn't known yet (a disc copy before the read finishes).
    sized: bool,
}

impl Download {
    pub fn start(l: &Listing, medium: Medium, bytes_per_sec: f64) -> Download {
        let (tx, rx) = channel();
        let base = l.base.clone();
        let pkg = l.entry.package.clone();
        let size = l.entry.size;
        let t = tx.clone();
        std::thread::spawn(move || {
            let run = || -> Result<Vec<u8>, String> {
                let (mut r, len) = base.open(&pkg)?;
                let mut out = Vec::with_capacity(len.unwrap_or(size) as usize);
                let mut buf = vec![0u8; 64 * 1024];
                loop {
                    let n = r.read(&mut buf).map_err(|e| e.to_string())?;
                    if n == 0 {
                        break;
                    }
                    out.extend_from_slice(&buf[..n]);
                    let _ = t.send(Msg::Got(out.len() as u64));
                    if out.len() as u64 > size.max(1) * 2 + (1 << 20) {
                        return Err("the package is larger than the catalogue says".into());
                    }
                }
                Ok(out)
            };
            let _ = t.send(match run() {
                Ok(d) => Msg::Data(d),
                Err(e) => Msg::Failed(e),
            });
        });
        Download { entry: l.entry.clone(), state: DlState::Downloading, medium, rx, tx, real: 0, sim: 0.0, rate: bytes_per_sec, data: None, sized: true }
    }

    /// 0..1
    pub fn progress(&self) -> f32 {
        match self.state {
            DlState::Downloading => (self.shown() as f64 / self.entry.size.max(1) as f64).min(1.0) as f32,
            _ => 1.0,
        }
    }

    fn shown(&self) -> u64 {
        (self.sim as u64).min(self.real)
    }

    /// Seconds left at the console's connection speed.
    pub fn remaining(&self) -> f64 {
        self.entry.size.saturating_sub(self.shown()) as f64 / self.rate
    }

    pub fn tick(&mut self, dt: f32) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Got(n) => self.real = n,
                Msg::Data(d) => {
                    self.real = d.len() as u64;
                    if !self.sized {
                        self.entry.size = self.real;
                        self.sized = true;
                    }
                    self.data = Some(d);
                }
                Msg::Failed(e) => self.state = DlState::Failed(e),
                Msg::Installed => self.state = DlState::Done,
            }
        }
        if self.state != DlState::Downloading {
            return;
        }
        self.sim += self.rate * dt as f64;
        if self.data.is_some() && self.sim >= self.real as f64 {
            self.state = DlState::Installing;
            let data = self.data.take().unwrap_or_default();
            let entry = self.entry.clone();
            let medium = self.medium;
            let tx = self.tx.clone();
            std::thread::spawn(move || {
                let _ = tx.send(match install(&data, &entry, medium) {
                    Ok(()) => Msg::Installed,
                    Err(e) => Msg::Failed(e),
                });
            });
        }
    }
}

fn install(data: &[u8], entry: &Entry, medium: Medium) -> Result<(), String> {
    if !entry.checksum.is_empty() && tandem_sdk::package::checksum(data) != entry.checksum.to_lowercase() {
        return Err("the download was damaged (checksum mismatch)".into());
    }
    if entry.id.is_empty() || entry.id.contains(['/', '\\', '.']) {
        return Err("bad game id in catalogue".into());
    }
    let games = games_dir(medium);
    let tmp = games.join(format!(".{}.part", entry.id));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    tandem_sdk::package::unpack(data, &tmp).map_err(|e| e.to_string())?;
    let mut e = entry.clone();
    if e.installed_size == 0 {
        e.installed_size = dir_size(&tmp);
    }
    std::fs::write(tmp.join("store.toml"), toml::to_string(&e).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let dest = games.join(&entry.id);
    let _ = std::fs::remove_dir_all(&dest);
    std::fs::rename(&tmp, &dest).map_err(|e| e.to_string())?;
    Ok(())
}

fn dir_size(p: &Path) -> u64 {
    std::fs::read_dir(p)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| {
            let p = e.path();
            if p.is_dir() { dir_size(&p) } else { e.metadata().map(|m| m.len()).unwrap_or(0) }
        })
        .sum()
}

impl Download {
    /// Copies a disc's files to the drive (for games flagged "both"), at
    /// the drive's read speed.
    pub fn from_disc(src: &crate::drive::Source, entry: Entry, medium: Medium) -> Download {
        let (tx, rx) = channel();
        let t = tx.clone();
        let mut e = entry;
        e.checksum.clear();
        // the directory is quick to read; the size makes the progress bar honest
        let disc = crate::runtime::conduit::Disc::open(&src);
        e.size = disc.files.iter().map(|f| f.size as u64 + f.path.len() as u64 + 6).sum::<u64>() + 8;
        std::thread::spawn(move || {
            let run = || -> Result<Vec<u8>, String> {
                let mut pkg = Vec::new();
                pkg.extend_from_slice(b"TPK1");
                pkg.extend_from_slice(&(disc.files.len() as u32).to_le_bytes());
                for (i, f) in disc.files.iter().enumerate() {
                    let data = disc.read(i, 0, f.size).ok_or_else(|| format!("can't read {} from the disc", f.path))?;
                    pkg.extend_from_slice(&(f.path.len() as u16).to_le_bytes());
                    pkg.extend_from_slice(f.path.as_bytes());
                    pkg.extend_from_slice(&(data.len() as u32).to_le_bytes());
                    pkg.extend_from_slice(&data);
                    let _ = t.send(Msg::Got(pkg.len() as u64));
                }
                Ok(pkg)
            };
            let _ = t.send(match run() {
                Ok(d) => Msg::Data(d),
                Err(e) => Msg::Failed(e),
            });
        });
        Download { entry: e, state: DlState::Downloading, medium, rx, tx, real: 0, sim: 0.0, rate: DISC_COPY_RATE, data: None, sized: false }
    }
}

/// Bay A's DVD drive reads about 5 MB/s when copying a whole disc.
const DISC_COPY_RATE: f64 = 5_000_000.0;
