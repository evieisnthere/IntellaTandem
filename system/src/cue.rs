//! CUE sheets: the usual way a whole CD is kept on a hard drive. A .cue
//! names one or more .bin files of raw 2352-byte sectors and says where
//! each track starts. Audio tracks play straight from the .bin; a data
//! track (MODE1/MODE2) is read as 2048-byte sectors, so a game or mixed-mode
//! disc boots from it too.

use std::fs::File;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub struct CueTrack {
    pub number: u8,
    pub file: PathBuf,
    /// Byte offset of INDEX 01 in `file`.
    pub offset: u64,
    /// Bytes per sector in `file` (2352 raw, or 2048 for MODE1/2048).
    pub stride: u64,
    /// Where the 2048 bytes of user data sit in a raw data sector.
    pub skip: u64,
    pub sectors: u32,
    pub audio: bool,
    /// Address on the disc, as the TOC would give it (without the 150-frame lead-in).
    pub lba: u32,
    pub title: Option<String>,
    pub performer: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Cue {
    pub title: Option<String>,
    pub performer: Option<String>,
    pub tracks: Vec<CueTrack>,
    /// LBA of the lead-out.
    pub leadout: u32,
}

fn msf(s: &str) -> Option<u64> {
    let mut it = s.split(':').map(|x| x.trim().parse::<u64>().ok());
    let (m, s, f) = (it.next()??, it.next()??, it.next()??);
    Some((m * 60 + s) * 75 + f)
}

/// The rest of a line after its keyword, unquoted.
fn arg(rest: &str) -> String {
    let r = rest.trim();
    if let Some(q) = r.strip_prefix('"') {
        q.split('"').next().unwrap_or("").to_string()
    } else {
        r.split_whitespace().next().unwrap_or("").to_string()
    }
}

/// Finds a file next to the sheet; cue sheets made on Windows often get the
/// case wrong.
fn resolve(dir: &Path, name: &str) -> PathBuf {
    let direct = dir.join(name);
    if direct.exists() {
        return direct;
    }
    let base = Path::new(name).file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    std::fs::read_dir(dir)
        .ok()
        .and_then(|rd| rd.flatten().map(|e| e.path()).find(|p| p.file_name().is_some_and(|n| n.to_string_lossy().to_lowercase() == base)))
        .unwrap_or(direct)
}

pub fn parse(path: &Path) -> Option<Cue> {
    let bytes = std::fs::read(path).ok()?;
    // UTF-8 with or without BOM; otherwise treat as Latin-1.
    let text = match std::str::from_utf8(&bytes) {
        Ok(s) => s.trim_start_matches('\u{feff}').to_string(),
        Err(_) => bytes.iter().map(|&b| b as char).collect(),
    };
    let dir = path.parent().unwrap_or(Path::new("."));
    let mut cue = Cue::default();
    // (file, track number, mode, index01 frames in file, title, performer)
    struct Raw {
        file: usize,
        number: u8,
        mode: String,
        index1: Option<u64>,
        title: Option<String>,
        performer: Option<String>,
    }
    let mut files: Vec<PathBuf> = Vec::new();
    let mut raws: Vec<Raw> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        let (kw, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        match kw.to_ascii_uppercase().as_str() {
            "FILE" => {
                // FILE "name with spaces.bin" BINARY
                let name = arg(rest);
                files.push(resolve(dir, &name));
            }
            "TRACK" => {
                let mut it = rest.split_whitespace();
                let number = it.next().and_then(|n| n.parse().ok()).unwrap_or(raws.len() as u8 + 1);
                let mode = it.next().unwrap_or("AUDIO").to_ascii_uppercase();
                raws.push(Raw { file: files.len().saturating_sub(1), number, mode, index1: None, title: None, performer: None });
            }
            "INDEX" => {
                let mut it = rest.split_whitespace();
                if it.next().and_then(|n| n.parse::<u32>().ok()) == Some(1) {
                    if let (Some(r), Some(t)) = (raws.last_mut(), it.next().and_then(msf)) {
                        r.index1 = Some(t);
                    }
                }
            }
            "TITLE" => match raws.last_mut() {
                Some(r) => r.title = Some(arg(rest)),
                None => cue.title = Some(arg(rest)),
            },
            "PERFORMER" => match raws.last_mut() {
                Some(r) => r.performer = Some(arg(rest)),
                None => cue.performer = Some(arg(rest)),
            },
            _ => {}
        }
    }
    if files.is_empty() || raws.is_empty() {
        return None;
    }
    // Lay the files end to end on the disc.
    let stride_of = |mode: &str| if mode.ends_with("/2048") { 2048u64 } else { 2352 };
    let mut base = 0u64; // disc frames before this file
    for (fi, f) in files.iter().enumerate() {
        let in_file: Vec<usize> = (0..raws.len()).filter(|&i| raws[i].file == fi).collect();
        let stride = in_file.first().map(|&i| stride_of(&raws[i].mode)).unwrap_or(2352);
        let len = std::fs::metadata(f).map(|m| m.len()).unwrap_or(0);
        let file_frames = len / stride;
        for (k, &i) in in_file.iter().enumerate() {
            let r = &raws[i];
            let start = r.index1.unwrap_or(0);
            // the next track's pregap (INDEX 00) belongs to this one, as on a real disc
            let end = in_file.get(k + 1).and_then(|&j| raws[j].index1).unwrap_or(file_frames);
            let audio = r.mode == "AUDIO";
            let stride = stride_of(&r.mode);
            cue.tracks.push(CueTrack {
                number: r.number,
                file: f.clone(),
                offset: start * stride,
                stride,
                skip: if stride == 2048 { 0 } else if r.mode.starts_with("MODE2") { 24 } else { 16 },
                sectors: end.saturating_sub(start) as u32,
                audio,
                lba: (base + start) as u32,
                title: r.title.clone(),
                performer: r.performer.clone(),
            });
        }
        base += file_frames;
    }
    cue.leadout = base as u32;
    Some(cue)
}

/// Reads 2048-byte data sectors from a disc image: a plain .iso, or the
/// first data track of a .cue/.bin.
pub struct SectorReader {
    file: File,
    offset: u64,
    stride: u64,
    skip: u64,
}

impl SectorReader {
    pub fn open(path: &Path) -> std::io::Result<SectorReader> {
        if path.extension().is_some_and(|x| x.eq_ignore_ascii_case("cue")) {
            let cue = parse(path).ok_or_else(|| std::io::Error::other("unreadable cue sheet"))?;
            let t = cue.tracks.iter().find(|t| !t.audio).ok_or_else(|| std::io::Error::other("no data track"))?;
            return Ok(SectorReader { file: File::open(&t.file)?, offset: t.offset, stride: t.stride, skip: t.skip });
        }
        Ok(SectorReader { file: File::open(path)?, offset: 0, stride: 2048, skip: 0 })
    }

    /// `buf` may span several sectors.
    pub fn read(&self, lba: u32, buf: &mut [u8]) -> bool {
        if self.stride == 2048 {
            return self.file.read_exact_at(buf, self.offset + lba as u64 * 2048).is_ok();
        }
        for (k, chunk) in buf.chunks_mut(2048).enumerate() {
            let at = self.offset + (lba as u64 + k as u64) * self.stride + self.skip;
            if self.file.read_exact_at(chunk, at).is_err() {
                return false;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_and_multi_file() {
        let dir = std::env::temp_dir().join(format!("cue-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("Disc.bin"), vec![0u8; 2352 * 1000]).unwrap();
        std::fs::write(
            dir.join("a.cue"),
            "PERFORMER \"Band\"\nTITLE \"Album\"\nFILE \"disc.BIN\" BINARY\n  TRACK 01 AUDIO\n    TITLE \"One\"\n    INDEX 01 00:00:00\n  TRACK 02 AUDIO\n    INDEX 00 00:04:00\n    INDEX 01 00:06:00\n",
        )
        .unwrap();
        let c = parse(&dir.join("a.cue")).unwrap();
        assert_eq!(c.title.as_deref(), Some("Album"));
        assert_eq!(c.tracks.len(), 2);
        assert_eq!(c.tracks[0].sectors, 450);
        assert_eq!(c.tracks[1].lba, 450);
        assert_eq!(c.tracks[1].sectors, 550);
        assert_eq!(c.leadout, 1000);
        assert!(c.tracks[0].file.exists());

        std::fs::write(dir.join("t1.bin"), vec![0u8; 2352 * 300]).unwrap();
        std::fs::write(dir.join("t2.bin"), vec![0u8; 2352 * 200]).unwrap();
        std::fs::write(dir.join("b.cue"), "FILE \"t1.bin\" BINARY\nTRACK 01 MODE1/2352\nINDEX 01 00:00:00\nFILE \"t2.bin\" BINARY\nTRACK 02 AUDIO\nINDEX 00 00:00:00\nINDEX 01 00:02:00\n").unwrap();
        let c = parse(&dir.join("b.cue")).unwrap();
        assert!(!c.tracks[0].audio);
        assert_eq!(c.tracks[1].lba, 450);
        assert_eq!(c.tracks[1].sectors, 50);
        assert_eq!(c.leadout, 500);
        std::fs::remove_dir_all(dir).ok();
    }
}
