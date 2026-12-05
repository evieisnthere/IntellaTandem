//! Builds Lumen Prix's disc folder (or PIP's, with `pip OUT_DIR`).
//!
//!     cargo run -p assets --target x86_64-unknown-linux-gnu -- OUT_DIR
//!     cargo run -p assets --target x86_64-unknown-linux-gnu -- pip OUT_DIR
//!
//! Writes the track path, streamed track sections, textures and fonts
//! (everything LZ-compressed for the Conduit), plus `map.png` for checking
//! the layout.

mod cover;
mod geo;
mod img;
mod music;
mod pip;
mod rollout;
mod textures;

use std::path::{Path, PathBuf};

use common::{build_path, HARBOUR_LOOP};

pub fn write_lz(dir: &Path, name: &str, data: &[u8]) {
    let p = dir.join(name);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, lumen::lz::compress(data)).unwrap();
}

fn main() {
    let sdk = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../sdk");
    if std::env::args().nth(1).as_deref() == Some("sampler") {
        pip::sampler(&PathBuf::from(std::env::args().nth(2).unwrap_or_else(|| "sampler".into())));
        return;
    }
    if std::env::args().nth(1).as_deref() == Some("rollout") {
        let out = PathBuf::from(std::env::args().nth(2).unwrap_or_else(|| "disc".into()));
        std::fs::create_dir_all(&out).unwrap();
        rollout::build(&out, &sdk);
        println!("disc written to {}", out.display());
        return;
    }
    if std::env::args().nth(1).as_deref() == Some("pip") {
        let out = PathBuf::from(std::env::args().nth(2).unwrap_or_else(|| "disc".into()));
        std::fs::create_dir_all(&out).unwrap();
        pip::build(&out, &sdk);
        println!("disc written to {}", out.display());
        return;
    }
    let out = PathBuf::from(std::env::args().nth(1).unwrap_or_else(|| "disc".into()));
    std::fs::create_dir_all(&out).unwrap();

    let path = build_path(HARBOUR_LOOP);
    println!("track: {:.0} m, {} samples, {} sections", path.length(), path.samples.len(), path.sections());
    std::fs::create_dir_all(out.join("TRACK")).unwrap();
    std::fs::write(out.join("TRACK/PATH.BIN"), path.encode()).unwrap();

    let sections = geo::build(&path);
    let mut total = 0;
    let mut packed = 0;
    for (i, s) in sections.iter().enumerate() {
        let raw = s.encode();
        let lz = lumen::lz::compress(&raw);
        total += raw.len();
        packed += lz.len();
        std::fs::write(out.join(format!("TRACK/S{:03}.LZ", i)), lz).unwrap();
    }
    let tris: usize = sections.iter().map(|s| s.indices.len() / 3).sum();
    println!("sections: {} tris, {} KB -> {} KB packed", tris, total / 1024, packed / 1024);

    textures::build(&out, &sdk);
    music::build(&out);
    cover::build(&out, &sdk);
    img::map(&path, &sections, &out.join("map.png"));
    println!("disc written to {}", out.display());
}
