//! Store packages: one file holding a game's disc folder, so the same build
//! ships on disc and in the store.
//!
//! `.tpkg`: "TPK1", file count (u32), then per file: path length (u16),
//! path (UTF-8, `/`-separated), size (u32), data. The console installs a
//! package to the HDD (or the Network module's cache drive) and runs it like
//! a disc, at that drive's speed.
//!
//! The catalogue entry (`ID.toml`) is what a store repository lists.

use std::path::Path;

fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) -> std::io::Result<()> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)?.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let p = e.path();
        if p.is_dir() {
            walk(root, &p, out)?;
        } else if let Ok(rel) = p.strip_prefix(root) {
            out.push(rel.to_string_lossy().replace('\\', "/"));
        }
    }
    Ok(())
}

fn fnv(data: &[u8]) -> u64 {
    data.iter().fold(0xcbf29ce484222325u64, |h, &b| (h ^ b as u64).wrapping_mul(0x100000001b3))
}

/// Reads a key from the disc's TANDEM.TOML (simple `key = "value"` lines).
fn manifest_value(text: &str, key: &str) -> String {
    text.lines()
        .filter_map(|l| l.split_once('='))
        .find(|(k, _)| k.trim() == key)
        .map(|(_, v)| v.trim().trim_matches('"').to_string())
        .unwrap_or_default()
}

/// Escapes a string for a TOML basic string.
fn q(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Makes a store package and catalogue entry in `STORE/ID/`: `ID-VERSION.tpkg`,
/// `entry.toml` and, if the disc has `ART/ICON.PNG`, `icon.png`.
pub fn package(disc: &Path, store: &Path) -> std::io::Result<std::path::PathBuf> {
    let manifest = std::fs::read_to_string(disc.join("TANDEM.TOML"))?;
    let m = |k: &str| manifest_value(&manifest, k);
    let id = if m("id").is_empty() { "game".to_string() } else { m("id") };
    let version = if m("version").is_empty() { "1.0".to_string() } else { m("version") };
    let mut files = Vec::new();
    walk(disc, disc, &mut files)?;
    let mut pkg = Vec::new();
    pkg.extend_from_slice(b"TPK1");
    pkg.extend_from_slice(&(files.len() as u32).to_le_bytes());
    let mut unpacked = 0u64;
    for f in &files {
        let data = std::fs::read(disc.join(f))?;
        unpacked += data.len() as u64;
        pkg.extend_from_slice(&(f.len() as u16).to_le_bytes());
        pkg.extend_from_slice(f.as_bytes());
        pkg.extend_from_slice(&(data.len() as u32).to_le_bytes());
        pkg.extend_from_slice(&data);
    }
    let out_dir = store.join(&id);
    std::fs::create_dir_all(&out_dir)?;
    let pkg_name = format!("{}-{}.tpkg", id, version);
    let pkg_path = out_dir.join(&pkg_name);
    std::fs::write(&pkg_path, &pkg)?;
    let icon = disc.join("ART/ICON.PNG");
    let has_icon = icon.exists();
    if has_icon {
        std::fs::copy(&icon, out_dir.join("icon.png"))?;
    }
    let flag = match m("flag").as_str() {
        f @ ("disc" | "store" | "both") => f.to_string(),
        _ => "both".to_string(),
    };
    let mut e = String::new();
    e += &format!("id = {}\ntitle = {}\npublisher = {}\nyear = {}\nversion = {}\n", q(&id), q(&m("title")), q(&m("publisher")),
                  m("year").parse::<u32>().unwrap_or(2003), q(&version));
    e += &format!("genre = {}\nblurb = {}\nflag = {}\n", q(&m("genre")), q(&m("blurb")), q(&flag));
    e += &format!("package = {}\nsize = {}\ninstalled_size = {}\nchecksum = \"{:016x}\"\n", q(&format!("{}/{}", id, pkg_name)), pkg.len(), unpacked, fnv(&pkg));
    if has_icon {
        e += &format!("art = {}\n", q(&format!("{}/icon.png", id)));
    }
    std::fs::write(out_dir.join("entry.toml"), e)?;
    Ok(pkg_path)
}

/// Rebuilds `STORE/index.toml` from every `STORE/*/entry.toml`.
pub fn index(store: &Path) -> std::io::Result<usize> {
    let mut dirs: Vec<_> = std::fs::read_dir(store)?.flatten().map(|e| e.path()).filter(|p| p.join("entry.toml").exists()).collect();
    dirs.sort();
    let mut out = String::from("# Intella Store catalogue. Made by `tandem-sdk index`; edit the entries, not this file.\n");
    for d in &dirs {
        out += "\n[[game]]\n";
        out += &std::fs::read_to_string(d.join("entry.toml"))?;
    }
    std::fs::write(store.join("index.toml"), out)?;
    Ok(dirs.len())
}

/// The FNV-1a checksum the catalogue lists for a package.
pub fn checksum(data: &[u8]) -> String {
    format!("{:016x}", fnv(data))
}

/// Unpacks a package into a folder.
pub fn unpack(pkg: &[u8], dest: &Path) -> std::io::Result<()> {
    let bad = || std::io::Error::new(std::io::ErrorKind::InvalidData, "not a Tandem package");
    if pkg.get(..4) != Some(b"TPK1") {
        return Err(bad());
    }
    let n = u32::from_le_bytes(pkg[4..8].try_into().unwrap()) as usize;
    let mut i = 8;
    for _ in 0..n {
        let pl = u16::from_le_bytes(pkg.get(i..i + 2).ok_or_else(bad)?.try_into().unwrap()) as usize;
        let name = std::str::from_utf8(pkg.get(i + 2..i + 2 + pl).ok_or_else(bad)?).map_err(|_| bad())?;
        if name.contains("..") || name.starts_with('/') {
            return Err(bad());
        }
        i += 2 + pl;
        let size = u32::from_le_bytes(pkg.get(i..i + 4).ok_or_else(bad)?.try_into().unwrap()) as usize;
        i += 4;
        let data = pkg.get(i..i + size).ok_or_else(bad)?;
        i += size;
        let p = dest.join(name);
        std::fs::create_dir_all(p.parent().unwrap())?;
        std::fs::write(p, data)?;
    }
    Ok(())
}
