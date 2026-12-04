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

pub fn package(disc: &Path, out_dir: &Path) -> std::io::Result<std::path::PathBuf> {
    let manifest = std::fs::read_to_string(disc.join("TANDEM.TOML"))?;
    let id = manifest_value(&manifest, "id");
    let id = if id.is_empty() { "game".to_string() } else { id };
    let mut files = Vec::new();
    walk(disc, disc, &mut files)?;
    let mut pkg = Vec::new();
    pkg.extend_from_slice(b"TPK1");
    pkg.extend_from_slice(&(files.len() as u32).to_le_bytes());
    for f in &files {
        let data = std::fs::read(disc.join(f))?;
        pkg.extend_from_slice(&(f.len() as u16).to_le_bytes());
        pkg.extend_from_slice(f.as_bytes());
        pkg.extend_from_slice(&(data.len() as u32).to_le_bytes());
        pkg.extend_from_slice(&data);
    }
    std::fs::create_dir_all(out_dir)?;
    let pkg_path = out_dir.join(format!("{}.tpkg", id));
    std::fs::write(&pkg_path, &pkg)?;
    let entry = format!(
        "id = \"{id}\"\ntitle = \"{}\"\npublisher = \"{}\"\nyear = {}\nversion = \"{}\"\npackage = \"{id}.tpkg\"\nsize = {}\nchecksum = \"{:016x}\"\n",
        manifest_value(&manifest, "title"),
        manifest_value(&manifest, "publisher"),
        manifest_value(&manifest, "year").parse::<u32>().unwrap_or(2003),
        manifest_value(&manifest, "version"),
        pkg.len(),
        fnv(&pkg),
    );
    std::fs::write(out_dir.join(format!("{}.toml", id)), entry)?;
    Ok(pkg_path)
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
