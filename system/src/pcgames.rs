//! Games installed on the computer the console runs on, so a laptop or mini
//! PC under the TV can be the console for those too: Steam games (and the
//! non-Steam games added to Steam, which get Steam Input's controller
//! layouts), Minecraft instances from Prism Launcher and the Modrinth App,
//! and anything listed in `<config dir>/pcgames.toml`.
//!
//! The console launches a game, steps aside while it runs, and comes back
//! when it closes. Launchers like Steam start the game in another process,
//! so the game is watched for by its command line (Steam's `AppId=`, an
//! instance's folder).

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde::Deserialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Steam,
    /// A non-Steam game added to Steam.
    SteamShortcut,
    Prism,
    Modrinth,
    Custom,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Steam => "Steam",
            Kind::SteamShortcut => "Steam · added",
            Kind::Prism => "Prism Launcher",
            Kind::Modrinth => "Modrinth",
            Kind::Custom => "Your games",
        }
    }

    pub fn minecraft(self) -> bool {
        matches!(self, Kind::Prism | Kind::Modrinth)
    }
}

#[derive(Clone, Debug)]
pub struct PcGame {
    pub title: String,
    pub kind: Kind,
    /// Portrait art (Steam's 600×900 capsule) or any picture to crop.
    pub art: Option<PathBuf>,
    /// What to run.
    pub argv: Vec<String>,
    /// Whether `argv` is the game itself, or only asks a launcher to start it.
    pub direct: bool,
    /// Text in the game's command line that shows it's running.
    pub marker: Option<String>,
}

fn home() -> PathBuf {
    dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"))
}

fn expand(s: &str) -> String {
    match s.strip_prefix("~/") {
        Some(rest) => home().join(rest).to_string_lossy().to_string(),
        None => s.to_string(),
    }
}

fn on_path(prog: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(prog).is_file()))
}

/// Everything found, Steam first.
pub fn scan() -> Vec<PcGame> {
    let mut v = steam();
    v.extend(prism());
    v.extend(modrinth());
    v.extend(custom());
    v
}

// --------------------------------------------------------------------------
// Steam
// --------------------------------------------------------------------------

fn steam_roots() -> Vec<(PathBuf, bool)> {
    let h = home();
    let mut out: Vec<(PathBuf, bool)> = Vec::new();
    for (p, flatpak) in [
        (h.join(".steam/steam"), false),
        (h.join(".local/share/Steam"), false),
        (h.join(".steam/root"), false),
        (h.join(".var/app/com.valvesoftware.Steam/.local/share/Steam"), true),
    ] {
        if let Ok(c) = p.canonicalize() {
            if c.join("steamapps").is_dir() && !out.iter().any(|(o, _)| *o == c) {
                out.push((c, flatpak));
            }
        }
    }
    out
}

/// The values of every `"key" "value"` line with this key in a text VDF.
fn vdf_values(text: &str, key: &str) -> Vec<String> {
    let want = format!("\"{key}\"");
    text.lines()
        .filter_map(|l| {
            let l = l.trim();
            let rest = l.strip_prefix(&want)?.trim();
            let v = rest.strip_prefix('"')?.strip_suffix('"')?;
            Some(v.replace("\\\\", "\\"))
        })
        .collect()
}

/// Steam's own tools aren't games.
fn steam_tool(name: &str, id: u32) -> bool {
    const IDS: [u32; 8] = [228980, 1070560, 1391110, 1628350, 1493710, 2180100, 250820, 1161040];
    IDS.contains(&id)
        || ["Proton", "Steam Linux Runtime", "Steamworks Common", "SteamVR", "Steam Play"].iter().any(|t| name.starts_with(t))
}

fn steam_launch(root_flatpak: bool, url: String) -> Vec<String> {
    if root_flatpak {
        vec!["flatpak".into(), "run".into(), "com.valvesoftware.Steam".into(), url]
    } else if on_path("steam") {
        vec!["steam".into(), url]
    } else {
        vec!["xdg-open".into(), url]
    }
}

/// Steam's library art for an app: the portrait capsule, else the header.
fn steam_art(root: &Path, id: u32) -> Option<PathBuf> {
    let cache = root.join("appcache/librarycache");
    let old = cache.join(format!("{id}_library_600x900.jpg"));
    if old.exists() {
        return Some(old);
    }
    // newer clients: one folder per app, sometimes with hashed subfolders
    let dir = cache.join(id.to_string());
    let mut found: Vec<PathBuf> = Vec::new();
    let mut stack = vec![dir];
    while let Some(d) = stack.pop() {
        if let Ok(rd) = std::fs::read_dir(&d) {
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else {
                    found.push(p);
                }
            }
        }
    }
    let named = |n: &str| found.iter().find(|p| p.file_name().is_some_and(|f| f.to_string_lossy().starts_with(n))).cloned();
    named("library_600x900").or_else(|| named("library_capsule")).or_else(|| named("header")).or_else(|| {
        let h = cache.join(format!("{id}_header.jpg"));
        h.exists().then_some(h)
    })
}

fn steam() -> Vec<PcGame> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for (root, flatpak) in steam_roots() {
        let mut libs = vec![root.clone()];
        if let Ok(t) = std::fs::read_to_string(root.join("steamapps/libraryfolders.vdf")) {
            for p in vdf_values(&t, "path") {
                let p = PathBuf::from(p);
                if !libs.contains(&p) {
                    libs.push(p);
                }
            }
        }
        for lib in libs {
            let Ok(rd) = std::fs::read_dir(lib.join("steamapps")) else { continue };
            for e in rd.flatten() {
                let p = e.path();
                let n = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                if !(n.starts_with("appmanifest_") && n.ends_with(".acf")) {
                    continue;
                }
                let Ok(t) = std::fs::read_to_string(&p) else { continue };
                let id: u32 = vdf_values(&t, "appid").first().and_then(|s| s.parse().ok()).unwrap_or(0);
                let name = vdf_values(&t, "name").into_iter().next().unwrap_or_default();
                let flags: u32 = vdf_values(&t, "StateFlags").first().and_then(|s| s.parse().ok()).unwrap_or(0);
                if id == 0 || name.is_empty() || flags & 4 == 0 || steam_tool(&name, id) || !seen.insert(id) {
                    continue;
                }
                out.push(PcGame {
                    title: name,
                    kind: Kind::Steam,
                    art: steam_art(&root, id),
                    argv: steam_launch(flatpak, format!("steam://rungameid/{id}")),
                    direct: false,
                    marker: Some(format!("AppId={id}")),
                });
            }
        }
        out.extend(steam_shortcuts(&root, flatpak));
    }
    out.sort_by_key(|g| g.title.to_lowercase());
    out
}

/// Non-Steam games added to Steam: userdata/*/config/shortcuts.vdf, a
/// binary VDF.
fn steam_shortcuts(root: &Path, flatpak: bool) -> Vec<PcGame> {
    let mut out = Vec::new();
    let Ok(users) = std::fs::read_dir(root.join("userdata")) else { return out };
    for u in users.flatten() {
        let cfg = u.path().join("config");
        let Ok(bytes) = std::fs::read(cfg.join("shortcuts.vdf")) else { continue };
        for entry in parse_shortcuts(&bytes) {
            let Some(name) = entry.get("appname").cloned() else { continue };
            let id: u32 = entry.get("appid").and_then(|s| s.parse::<i64>().ok()).map(|v| v as u32).unwrap_or(0);
            if id == 0 {
                continue;
            }
            let grid = cfg.join("grid");
            let art = ["p.png", "p.jpg", ".png", ".jpg"].iter().map(|s| grid.join(format!("{id}{s}"))).find(|p| p.exists());
            let game_id = ((id as u64) << 32) | 0x0200_0000;
            out.push(PcGame {
                title: name,
                kind: Kind::SteamShortcut,
                art,
                argv: steam_launch(flatpak, format!("steam://rungameid/{game_id}")),
                direct: false,
                marker: Some(format!("AppId={id}")),
            });
        }
    }
    out
}

/// The shortcuts in a binary VDF, as lower-cased key → value maps.
pub fn parse_shortcuts(b: &[u8]) -> Vec<std::collections::HashMap<String, String>> {
    let mut out = Vec::new();
    let mut i = 0usize;
    let cstr = |i: &mut usize| -> Option<String> {
        let end = b[*i..].iter().position(|&c| c == 0)? + *i;
        let s = String::from_utf8_lossy(&b[*i..end]).to_string();
        *i = end + 1;
        Some(s)
    };
    // depth 0: "shortcuts" map; depth 1: "0", "1"... maps; depth 2: fields
    let mut depth = 0;
    let mut cur: std::collections::HashMap<String, String> = Default::default();
    while i < b.len() {
        let t = b[i];
        i += 1;
        match t {
            0x00 => {
                let Some(_key) = cstr(&mut i) else { break };
                depth += 1;
                if depth == 2 {
                    cur = Default::default();
                }
            }
            0x01 => {
                let (Some(k), Some(v)) = (cstr(&mut i), cstr(&mut i)) else { break };
                if depth == 2 {
                    cur.insert(k.to_lowercase(), v);
                }
            }
            0x02 => {
                let Some(k) = cstr(&mut i) else { break };
                if i + 4 > b.len() {
                    break;
                }
                let v = i32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
                i += 4;
                if depth == 2 {
                    cur.insert(k.to_lowercase(), v.to_string());
                }
            }
            0x08 => {
                if depth == 2 {
                    out.push(std::mem::take(&mut cur));
                }
                if depth == 0 {
                    break;
                }
                depth -= 1;
            }
            _ => break,
        }
    }
    out
}

// --------------------------------------------------------------------------
// Minecraft: Prism Launcher and the Modrinth App
// --------------------------------------------------------------------------

fn prism() -> Vec<PcGame> {
    let h = home();
    let mut out = Vec::new();
    for (root, flatpak) in [
        (h.join(".local/share/PrismLauncher"), false),
        (h.join(".var/app/org.prismlauncher.PrismLauncher/data/PrismLauncher"), true),
    ] {
        let Ok(rd) = std::fs::read_dir(root.join("instances")) else { continue };
        let mut found: Vec<PcGame> = rd
            .flatten()
            .filter_map(|e| {
                let dir = e.path();
                let cfg = std::fs::read_to_string(dir.join("instance.cfg")).ok()?;
                let get = |k: &str| cfg.lines().find_map(|l| l.strip_prefix(&format!("{k}=")).map(|v| v.trim().to_string()));
                let id = dir.file_name()?.to_string_lossy().to_string();
                let title = get("name").filter(|s| !s.is_empty()).unwrap_or_else(|| id.clone());
                let icon = get("iconKey").and_then(|k| ["png", "jpg"].iter().map(|x| root.join("icons").join(format!("{k}.{x}"))).find(|p| p.exists()));
                let argv = if flatpak {
                    vec!["flatpak".into(), "run".into(), "org.prismlauncher.PrismLauncher".into(), "--launch".into(), id]
                } else {
                    let prog = if on_path("prismlauncher") { "prismlauncher" } else { "PrismLauncher" };
                    vec![prog.into(), "--launch".into(), id]
                };
                Some(PcGame { title, kind: Kind::Prism, art: icon, argv, direct: false, marker: Some(dir.to_string_lossy().to_string()) })
            })
            .collect();
        found.sort_by_key(|g| g.title.to_lowercase());
        out.extend(found);
    }
    out
}

fn modrinth() -> Vec<PcGame> {
    let h = home();
    let mut out = Vec::new();
    for root in [
        h.join(".local/share/ModrinthApp"),
        h.join(".local/share/com.modrinth.theseus"),
        h.join(".var/app/com.modrinth.ModrinthApp/data/ModrinthApp"),
    ] {
        let Ok(rd) = std::fs::read_dir(root.join("profiles")) else { continue };
        let mut found: Vec<PcGame> = rd
            .flatten()
            .filter(|e| e.path().is_dir())
            .map(|e| {
                let dir = e.path();
                let id = dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                let icon = ["icon.png", "icon.jpg"].iter().map(|n| dir.join(n)).find(|p| p.exists());
                // the app's own deep link (what its desktop shortcuts use)
                let url = format!("modrinth://launch/instance/{}", url_encode(&id));
                PcGame {
                    title: id,
                    kind: Kind::Modrinth,
                    art: icon,
                    argv: vec!["xdg-open".into(), url],
                    direct: false,
                    marker: Some(dir.to_string_lossy().to_string()),
                }
            })
            .collect();
        found.sort_by_key(|g| g.title.to_lowercase());
        out.extend(found);
    }
    out
}

fn url_encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

// --------------------------------------------------------------------------
// Your own: pcgames.toml
// --------------------------------------------------------------------------

#[derive(Deserialize)]
struct CustomFile {
    #[serde(default)]
    game: Vec<CustomGame>,
}

#[derive(Deserialize)]
struct CustomGame {
    title: String,
    /// A command line, run by the shell: `wine "~/Games/VotV/VotV.exe"`.
    command: String,
    #[serde(default)]
    art: Option<String>,
    /// Text in the running game's command line, for games whose launcher
    /// exits straight away.
    #[serde(default)]
    watch: Option<String>,
}

const EXAMPLE: &str = r#"# Games for the Intella Tandem's PC Library that aren't in Steam or a
# Minecraft launcher. Each [[game]] needs a title and a command.
#
# For controller support in a game that has none (or only a little), the
# easiest way is to add it to Steam as a non-Steam game instead: it then
# shows up in the PC Library on its own, runs through Proton if it's a
# Windows game, and Steam Input maps the controller to keys and mouse
# (community layouts exist for many games).
#
# [[game]]
# title = "Voices of the Void"
# command = 'wine "~/Games/VotV/WindowsNoEditor/VotV.exe"'
# art = "~/Games/VotV/cover.png"      # optional, portrait looks best
# watch = "VotV"                      # optional: text in the game's command line
"#;

pub fn custom_file() -> Option<PathBuf> {
    crate::config::config_dir().map(|d| d.join("pcgames.toml"))
}

fn custom() -> Vec<PcGame> {
    let Some(path) = custom_file() else { return Vec::new() };
    if !path.exists() {
        if let Some(d) = path.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(&path, EXAMPLE);
        return Vec::new();
    }
    let Ok(text) = std::fs::read_to_string(&path) else { return Vec::new() };
    let Ok(f) = toml::from_str::<CustomFile>(&text) else { return Vec::new() };
    f.game
        .into_iter()
        .map(|g| {
            let command = g.command.replace("~/", &format!("{}/", home().display()));
            PcGame {
                title: g.title,
                kind: Kind::Custom,
                art: g.art.map(|a| PathBuf::from(expand(&a))),
                argv: vec!["sh".into(), "-c".into(), command],
                direct: true,
                marker: g.watch,
            }
        })
        .collect()
}

// --------------------------------------------------------------------------
// Playing
// --------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// Asked to start; waiting for the game to appear.
    Starting,
    Running,
    Ended,
    /// It never appeared.
    Failed,
}

pub struct Session {
    pub game: PcGame,
    child: Option<Child>,
    started: Instant,
    seen: bool,
    missing_since: Option<Instant>,
    last_check: Option<Instant>,
    pub state: State,
}

/// How long a launcher may take to start a game (Steam may update it first).
const START_TIMEOUT: Duration = Duration::from_secs(240);

impl Session {
    pub fn launch(game: &PcGame) -> Result<Session, String> {
        let (prog, args) = game.argv.split_first().ok_or("nothing to run")?;
        let mut cmd = Command::new(prog);
        cmd.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        // its own session, so it outlives the console if need be
        unsafe {
            use std::os::unix::process::CommandExt;
            cmd.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
        let child = cmd.spawn().map_err(|e| format!("couldn't run {prog}: {e}"))?;
        Ok(Session { game: game.clone(), child: Some(child), started: Instant::now(), seen: false, missing_since: None, last_check: None, state: State::Starting })
    }

    /// Check on the game (cheap to call every frame; looks once a second).
    pub fn poll(&mut self) -> State {
        if matches!(self.state, State::Ended | State::Failed) {
            return self.state;
        }
        if self.last_check.is_some_and(|t| t.elapsed() < Duration::from_millis(900)) {
            return self.state;
        }
        self.last_check = Some(Instant::now());
        let child_alive = match &mut self.child {
            Some(c) => match c.try_wait() {
                Ok(None) => true,
                _ => {
                    self.child = None;
                    false
                }
            },
            None => false,
        };
        let marked = self.game.marker.as_deref().is_some_and(running_with);
        let alive = marked || (self.game.direct && child_alive);
        if alive {
            self.seen = true;
            self.missing_since = None;
            self.state = State::Running;
        } else if self.seen {
            // gone for a few seconds (not just between a launcher and its game)
            let since = *self.missing_since.get_or_insert_with(Instant::now);
            if since.elapsed() > Duration::from_secs(3) {
                self.state = State::Ended;
            }
        } else if self.started.elapsed() > START_TIMEOUT || (self.game.direct && self.game.marker.is_none() && !child_alive) {
            self.state = if self.game.direct { State::Ended } else { State::Failed };
        }
        self.state
    }

    /// Close the game: its process and everything it started.
    pub fn stop(&mut self) {
        let mut roots: Vec<i32> = Vec::new();
        if let Some(c) = &self.child {
            roots.push(c.id() as i32);
        }
        if let Some(m) = &self.game.marker {
            roots.extend(pids_with(m));
        }
        let mut all = roots.clone();
        all.extend(descendants(&roots));
        for pid in all {
            // SAFETY: plain signal to a process of ours.
            unsafe { libc::kill(pid, libc::SIGTERM) };
        }
        if let Some(c) = &self.child {
            // it was started in its own session: the whole group
            unsafe { libc::kill(-(c.id() as i32), libc::SIGTERM) };
        }
        self.state = State::Ended;
    }

    pub fn seconds(&self) -> f32 {
        self.started.elapsed().as_secs_f32()
    }
}

/// Whether any of this user's processes has `marker` in its command line.
pub fn running_with(marker: &str) -> bool {
    !pids_with(marker).is_empty()
}

/// Every process started (directly or not) by one of `roots`.
fn descendants(roots: &[i32]) -> Vec<i32> {
    let mut parent: Vec<(i32, i32)> = Vec::new();
    if let Ok(rd) = std::fs::read_dir("/proc") {
        for e in rd.flatten() {
            let Some(pid) = e.file_name().to_str().and_then(|s| s.parse::<i32>().ok()) else { continue };
            if let Ok(stat) = std::fs::read_to_string(e.path().join("stat")) {
                // "pid (comm) state ppid ...": comm may hold spaces, so split after ')'
                if let Some(ppid) = stat.rsplit_once(')').and_then(|(_, r)| r.split_whitespace().nth(1)).and_then(|s| s.parse().ok()) {
                    parent.push((pid, ppid));
                }
            }
        }
    }
    let mut out: Vec<i32> = Vec::new();
    let mut frontier = roots.to_vec();
    while let Some(p) = frontier.pop() {
        for &(c, pp) in &parent {
            if pp == p && !out.contains(&c) && !roots.contains(&c) {
                out.push(c);
                frontier.push(c);
            }
        }
    }
    out
}

/// Processes with `marker` in their command line (not the launcher asking for it).
fn pids_with(marker: &str) -> Vec<i32> {
    let mut found = Vec::new();
    let me = std::process::id();
    let Ok(rd) = std::fs::read_dir("/proc") else { return found };
    for e in rd.flatten() {
        let name = e.file_name();
        let Some(pid) = name.to_str().and_then(|s| s.parse::<u32>().ok()) else { continue };
        if pid == me {
            continue;
        }
        if let Ok(raw) = std::fs::read(e.path().join("cmdline")) {
            if raw.is_empty() {
                continue;
            }
            let line: String = String::from_utf8_lossy(&raw).replace('\0', " ");
            // the launcher's own command line names the game too: skip it
            if line.contains("steam://rungameid/") || line.contains("--launch ") || line.starts_with("xdg-open") {
                continue;
            }
            if line.contains(marker) {
                found.push(pid as i32);
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_vdf() {
        // \0shortcuts\0 \00\0 \02appid\0<i32> \01AppName\0Voices\0 \08 \08 \08
        let mut b = vec![0u8];
        b.extend(b"shortcuts\0");
        b.push(0);
        b.extend(b"0\0");
        b.push(2);
        b.extend(b"appid\0");
        b.extend((-123456789i32).to_le_bytes());
        b.push(1);
        b.extend(b"AppName\0Voices of the Void\0");
        b.push(1);
        b.extend(b"Exe\0\"/games/VotV.exe\"\0");
        b.extend([8, 8, 8]);
        let s = parse_shortcuts(&b);
        assert_eq!(s.len(), 1);
        assert_eq!(s[0]["appname"], "Voices of the Void");
        assert_eq!(s[0]["appid"].parse::<i64>().unwrap() as u32, (-123456789i32) as u32);
    }

    #[test]
    fn text_vdf() {
        let t = "\"AppState\"\n{\n\t\"appid\"\t\t\"620\"\n\t\"name\"\t\t\"Portal 2\"\n\t\"StateFlags\"\t\t\"4\"\n}";
        assert_eq!(vdf_values(t, "name"), vec!["Portal 2"]);
        assert_eq!(vdf_values(t, "appid"), vec!["620"]);
    }
}
