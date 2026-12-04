//! tandem-sdk: tools for making Intella Tandem games.
//!
//!     tandem-sdk asm SHADER.tsa OUT.bin           assemble a vertex or pixel program
//!     tandem-sdk master DIR OUT.iso [LABEL]       master a disc image (ISO 9660)
//!     tandem-sdk font FONT.ttf SIZE OUT.font [--slant S]
//!                                                 bake a font into an ARGB4444 atlas
//!     tandem-sdk package DISC_DIR STORE_DIR       make a store package and catalogue entry in STORE_DIR/ID/
//!     tandem-sdk index STORE_DIR                  rebuild the store's index.toml from its entries
//!     tandem-sdk lz IN OUT                        compress for the Conduit's LZ unit

use tandem_sdk::{font, iso, package};

use std::path::Path;
use std::process::exit;

fn usage() -> ! {
    eprintln!("usage:\n  tandem-sdk asm SHADER.tsa OUT.bin\n  tandem-sdk master DIR OUT.iso [LABEL]\n  tandem-sdk font FONT.ttf SIZE OUT.font [--slant S]\n  tandem-sdk package DISC_DIR STORE_DIR\n  tandem-sdk index STORE_DIR\n  tandem-sdk lz IN OUT");
    exit(2)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |i: usize| args.get(i).cloned().unwrap_or_else(|| usage());
    match args.first().map(String::as_str) {
        Some("asm") => {
            let src = std::fs::read_to_string(arg(1)).unwrap_or_else(|e| { eprintln!("{}: {}", arg(1), e); exit(1) });
            match lumen::shader::assemble(&src) {
                Ok(p) => {
                    let words = p.encode();
                    let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
                    std::fs::write(arg(2), bytes).expect("write");
                    println!("{} instructions ({} texture, {} arithmetic)", p.code.len(), p.texture_ops(), p.arith_ops());
                }
                Err(e) => {
                    eprintln!("{}: {}", arg(1), e);
                    exit(1)
                }
            }
        }
        Some("master") => {
            let label = args.get(3).cloned().unwrap_or_else(|| "TANDEM".into());
            match iso::master(Path::new(&arg(1)), Path::new(&arg(2)), &label) {
                Ok(n) => println!("{}: {:.1} MB ({})", arg(2), n as f64 / 1048576.0, if n <= 700 << 20 { "fits a CD" } else { "needs a DVD" }),
                Err(e) => {
                    eprintln!("master: {}", e);
                    exit(1)
                }
            }
        }
        Some("font") => {
            let size: f32 = arg(2).parse().unwrap_or_else(|_| usage());
            let slant = args.iter().position(|a| a == "--slant").and_then(|i| args.get(i + 1)).and_then(|s| s.parse().ok()).unwrap_or(0.0);
            let ttf = std::fs::read(arg(1)).expect("read font");
            let bytes = font::bake(&ttf, size, slant);
            std::fs::write(arg(3), &bytes).expect("write");
            println!("{}: {} bytes", arg(3), bytes.len());
        }
        Some("package") => match package::package(Path::new(&arg(1)), Path::new(&arg(2))) {
            Ok(p) => println!("{}", p.display()),
            Err(e) => {
                eprintln!("package: {}", e);
                exit(1)
            }
        },
        Some("index") => match package::index(Path::new(&arg(1))) {
            Ok(n) => println!("index.toml: {} games", n),
            Err(e) => {
                eprintln!("index: {}", e);
                exit(1)
            }
        },
        Some("lz") => {
            let data = std::fs::read(arg(1)).expect("read");
            let c = lumen::lz::compress(&data);
            std::fs::write(arg(2), &c).expect("write");
            println!("{} -> {} bytes", data.len(), c.len());
        }
        _ => usage(),
    }
}
