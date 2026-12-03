//! User profiles and saved data.
//!
//! On the host, under the console's data folder:
//!
//!     profiles/<id>/profile.toml     name, avatar, colour, play time
//!     profiles/<id>/saves/<game>/    one folder per game's saved data
//!     intella-key/                   the Intella Key (present = inserted)
//!     intella-key/<profile>/<game>/  saves copied to the key
//!
//! A game's save folder may hold `save.toml` with a `title` line, which is
//! what the saved data manager shows; otherwise it shows the folder name.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config::data_dir;

/// The line-art avatars a profile can choose from.
pub const AVATARS: [&str; 8] = ["Racer", "Star", "Note", "Wave", "Planet", "Bolt", "Cat", "Leaf"];

/// Profile colours: name and RGB.
pub const COLOURS: [(&str, [u8; 3]); 8] = [
    ("Blue", [79, 147, 238]),
    ("Teal", [40, 190, 180]),
    ("Green", [110, 200, 90]),
    ("Amber", [240, 170, 50]),
    ("Coral", [240, 100, 90]),
    ("Pink", [230, 110, 190]),
    ("Violet", [150, 110, 240]),
    ("Silver", [200, 206, 214]),
];

/// Internal flash for saves when no HDD is fitted.
pub const FLASH_BYTES: u64 = 16 * 1024 * 1024;
/// Intella Key capacity.
pub const KEY_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    #[serde(skip)]
    pub id: String,
    pub name: String,
    pub avatar: u8,
    pub colour: u8,
    pub created: String,
    pub play_minutes: u32,
}

impl Default for Profile {
    fn default() -> Self {
        Profile { id: String::new(), name: "Player".into(), avatar: 0, colour: 0, created: String::new(), play_minutes: 0 }
    }
}

impl Profile {
    pub fn colour_rgb(&self) -> [u8; 3] {
        COLOURS[self.colour as usize % COLOURS.len()].1
    }

    fn root() -> Option<PathBuf> {
        data_dir().map(|d| d.join("profiles"))
    }

    pub fn dir(&self) -> Option<PathBuf> {
        Self::root().map(|r| r.join(&self.id))
    }

    pub fn saves_dir(&self) -> Option<PathBuf> {
        self.dir().map(|d| d.join("saves"))
    }

    /// All profiles, oldest first.
    pub fn list() -> Vec<Profile> {
        let Some(root) = Self::root() else { return Vec::new() };
        let Ok(entries) = std::fs::read_dir(root) else { return Vec::new() };
        let mut out: Vec<Profile> = entries
            .flatten()
            .filter_map(|e| {
                let id = e.file_name().to_string_lossy().to_string();
                let s = std::fs::read_to_string(e.path().join("profile.toml")).ok()?;
                let mut p: Profile = toml::from_str(&s).ok()?;
                p.id = id;
                Some(p)
            })
            .collect();
        out.sort_by(|a, b| a.id.cmp(&b.id));
        out
    }

    /// Make a new profile with a fresh id and save it.
    pub fn create(name: &str, avatar: u8, colour: u8) -> Profile {
        let now = chrono::Local::now();
        let mut p = Profile {
            id: format!("p{}", now.format("%Y%m%d%H%M%S%3f")),
            name: name.into(),
            avatar,
            colour,
            created: now.format("%Y-%m-%d").to_string(),
            play_minutes: 0,
        };
        // ids must be unique even if two are made in the same millisecond
        let existing = Self::list();
        while existing.iter().any(|e| e.id == p.id) {
            p.id.push('x');
        }
        p.save();
        p
    }

    pub fn save(&self) {
        let Some(dir) = self.dir() else { return };
        let _ = std::fs::create_dir_all(dir.join("saves"));
        if let Ok(s) = toml::to_string_pretty(self) {
            let _ = std::fs::write(dir.join("profile.toml"), s);
        }
    }

    pub fn delete(&self) {
        if let Some(dir) = self.dir() {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

#[derive(Clone, Debug)]
pub struct Save {
    pub title: String,
    pub path: PathBuf,
    pub bytes: u64,
    pub modified: String,
}

#[derive(Deserialize)]
struct SaveMeta {
    title: Option<String>,
}

pub fn dir_size(p: &Path) -> u64 {
    match std::fs::metadata(p) {
        Ok(m) if m.is_file() => m.len(),
        Ok(m) if m.is_dir() => std::fs::read_dir(p)
            .map(|rd| rd.flatten().map(|e| dir_size(&e.path())).sum())
            .unwrap_or(0),
        _ => 0,
    }
}

/// Every game's saved data in a folder.
pub fn list_saves(dir: &Path) -> Vec<Save> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out: Vec<Save> = entries
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| {
            let path = e.path();
            let title = std::fs::read_to_string(path.join("save.toml"))
                .ok()
                .and_then(|s| toml::from_str::<SaveMeta>(&s).ok())
                .and_then(|m| m.title)
                .unwrap_or_else(|| e.file_name().to_string_lossy().to_string());
            let modified = e
                .metadata()
                .and_then(|m| m.modified())
                .map(|t| chrono::DateTime::<chrono::Local>::from(t).format("%d/%m/%Y").to_string())
                .unwrap_or_default();
            Save { title, bytes: dir_size(&path), path, modified }
        })
        .collect();
    out.sort_by(|a, b| a.title.to_lowercase().cmp(&b.title.to_lowercase()));
    out
}

pub fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let target = to.join(e.file_name());
        if e.path().is_dir() {
            copy_dir(&e.path(), &target)?;
        } else {
            std::fs::copy(e.path(), target)?;
        }
    }
    Ok(())
}

/// The Intella Key's folder, if a key is inserted.
pub fn intella_key() -> Option<PathBuf> {
    data_dir().map(|d| d.join("intella-key")).filter(|p| p.is_dir())
}

/// Insert or remove the Intella Key (from the host menu).
pub fn set_intella_key(inserted: bool) {
    let Some(p) = data_dir().map(|d| d.join("intella-key")) else { return };
    if inserted {
        let _ = std::fs::create_dir_all(p);
    } else if p.is_dir() {
        // Removing the key keeps its contents on the host: park it.
        let _ = std::fs::rename(&p, p.with_file_name("intella-key.removed"));
    }
}

/// Re-insert a previously removed key with its contents.
pub fn reinsert_intella_key() {
    let Some(d) = data_dir() else { return };
    let parked = d.join("intella-key.removed");
    if parked.is_dir() {
        let _ = std::fs::rename(parked, d.join("intella-key"));
    } else {
        set_intella_key(true);
    }
}

pub fn human_size(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{} KB", bytes.div_ceil(1024))
    } else {
        format!("{bytes} B")
    }
}
