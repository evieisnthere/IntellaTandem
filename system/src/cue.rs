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
    /// The sheet says the samples are big-endian (FILE ... MOTOROLA).
    pub motorola: bool,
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
    // a Windows path, or the wrong case
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name).to_lowercase();
    let entries: Vec<PathBuf> = std::fs::read_dir(dir).map(|rd| rd.flatten().map(|e| e.path()).collect()).unwrap_or_default();
    if let Some(p) = entries.iter().find(|p| p.file_name().is_some_and(|n| n.to_string_lossy().to_lowercase() == base)) {
        return p.clone();
    }
    // renamed since the sheet was written: the one .bin there
    let bins: Vec<&PathBuf> = entries.iter().filter(|p| ext_is(p, "bin")).collect();
    if bins.len() == 1 && ext_is(Path::new(&base), "bin") {
        return bins[0].clone();
    }
    direct
}

/// UTF-8 (with or without BOM), UTF-16 (some Windows tools), else Latin-1.
fn decode_text(bytes: &[u8]) -> String {
    let utf16 = |le: bool, b: &[u8]| -> String {
        let units: Vec<u16> = b.chunks_exact(2).map(|c| if le { u16::from_le_bytes([c[0], c[1]]) } else { u16::from_be_bytes([c[0], c[1]]) }).collect();
        String::from_utf16_lossy(&units)
    };
    match bytes {
        [0xFF, 0xFE, rest @ ..] => utf16(true, rest),
        [0xFE, 0xFF, rest @ ..] => utf16(false, rest),
        // UTF-16 without a BOM: every other byte zero
        [a, 0, ..] if *a != 0 && bytes.len() > 8 && bytes.iter().skip(1).step_by(2).take(32).all(|&b| b == 0) => utf16(true, bytes),
        _ => match std::str::from_utf8(bytes) {
            Ok(s) => s.trim_start_matches('\u{feff}').to_string(),
            Err(_) => bytes.iter().map(|&b| b as char).collect(),
        },
    }
}

/// Whether a file reads as a cue sheet (whatever it's called).
pub fn looks_like_sheet(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else { return false };
    if !meta.is_file() || meta.len() > 256 * 1024 || meta.len() < 10 {
        return false;
    }
    let Ok(b) = std::fs::read(path) else { return false };
    let t = decode_text(&b).to_ascii_uppercase();
    t.contains("FILE") && t.contains("TRACK")
}

fn ext_is(p: &Path, e: &str) -> bool {
    p.extension().is_some_and(|x| x.eq_ignore_ascii_case(e))
}

/// A disc image that goes by a cue sheet: a .cue, or a .bin (with or
/// without a sheet beside it).
pub fn is_cd_image(p: &Path) -> bool {
    ext_is(p, "cue") || ext_is(p, "bin")
}

/// The cue sheet for a disc image: a .cue itself; for a .bin, the sheet
/// beside it (WOTP.cue, or a sheet saved without an extension), else one
/// made up for it: the whole .bin as one track.
pub fn load(path: &Path) -> Option<Cue> {
    if !ext_is(path, "bin") {
        return parse(path);
    }
    let dir = path.parent().unwrap_or(Path::new("."));
    let stem = path.file_stem()?.to_string_lossy().to_lowercase();
    let siblings: Vec<PathBuf> = std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).collect();
    let named = |p: &PathBuf| {
        let n = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
        n == format!("{stem}.cue") || n == stem
    };
    for sheet in siblings.iter().filter(|p| named(p)).chain(siblings.iter().filter(|p| ext_is(p, "cue"))) {
        if let Some(c) = parse(sheet) {
            if c.tracks.iter().any(|t| t.file == path) || named(sheet) {
                return Some(c);
            }
        }
    }
    // no sheet: one track, audio unless it's a raw data track
    let len = std::fs::metadata(path).ok()?.len();
    let mut head = [0u8; 6];
    let f = File::open(path).ok()?;
    let data = f.read_exact_at(&mut head, 16 * 2352 + 16).is_ok() && &head[1..6] == b"CD001";
    let sectors = (len / 2352) as u32;
    Some(Cue {
        title: None,
        performer: None,
        tracks: vec![CueTrack {
            number: 1,
            file: path.to_path_buf(),
            offset: 0,
            stride: 2352,
            skip: 16,
            motorola: false,
            sectors,
            audio: !data,
            lba: 0,
            title: None,
            performer: None,
        }],
        leadout: sectors,
    })
}

pub fn parse(path: &Path) -> Option<Cue> {
    let bytes = std::fs::read(path).ok()?;
    if bytes.len() > 256 * 1024 {
        return None;
    }
    let text = decode_text(&bytes);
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
    let mut motorola: Vec<bool> = Vec::new();
    let mut raws: Vec<Raw> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        let (kw, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        match kw.to_ascii_uppercase().as_str() {
            "FILE" => {
                // FILE "name with spaces.bin" BINARY
                let name = arg(rest);
                motorola.push(rest.to_ascii_uppercase().trim_end().ends_with("MOTOROLA"));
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
                motorola: motorola[fi],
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

/// How the audio in a raw image is actually laid out. Rippers and converters
/// disagree: some write big-endian ("MOTOROLA") samples, some leave a WAV
/// header at the front, some shift everything by a byte. Played the wrong way
/// any of these is full-scale static, so listen first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub big_endian: bool,
    /// Bytes to add to every read.
    pub shift: u64,
}

/// Mean step between neighbouring samples over mean level: music is smooth
/// (well under 1), noise and misread bytes are not (about 1.4).
fn roughness(raw: &[u8], be: bool) -> f64 {
    let mut prev = [0i32; 2];
    let (mut step, mut level, mut n) = (0f64, 0f64, 0usize);
    for (k, b) in raw.chunks_exact(2).enumerate() {
        let v = if be { i16::from_be_bytes([b[0], b[1]]) } else { i16::from_le_bytes([b[0], b[1]]) } as i32;
        let c = k & 1;
        if k >= 2 {
            step += (v - prev[c]).unsigned_abs() as f64;
            level += v.unsigned_abs() as f64;
            n += 1;
        }
        prev[c] = v;
    }
    if n == 0 || level < n as f64 * 8.0 {
        return 0.0; // (near) silence reads fine any way round
    }
    step / level
}

/// Work out the layout of an audio track (None: it isn't audio at all).
pub fn sniff(file: &Path, offset: u64, len: u64, motorola: bool) -> Option<Layout> {
    use std::os::unix::fs::FileExt;
    let f = File::open(file).ok()?;
    let mut base = 0u64;
    let mut head = [0u8; 4096];
    let got = f.read_at(&mut head, 0).unwrap_or(0);
    if got >= 12 && &head[..4] == b"RIFF" && &head[8..12] == b"WAVE" {
        // a WAV renamed .bin: start after its "data" chunk header
        let mut at = 12usize;
        while at + 8 <= got {
            let size = u32::from_le_bytes([head[at + 4], head[at + 5], head[at + 6], head[at + 7]]) as usize;
            if &head[at..at + 4] == b"data" {
                base = at as u64 + 8;
                break;
            }
            at += 8 + size + (size & 1);
        }
    }
    // a few windows from through the track
    let mut samples = Vec::new();
    for k in 1..=6u64 {
        let at = offset + base + len * k / 8 / 4 * 4;
        let mut buf = vec![0u8; 16 * 1024 + 4];
        if f.read_at(&mut buf, at).unwrap_or(0) == buf.len() {
            samples.push(buf);
        }
    }
    if samples.is_empty() {
        return Some(Layout { big_endian: motorola, shift: base });
    }
    // a data sector's sync pattern where audio should be
    let sync = [0u8, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0];
    let mut first = [0u8; 12];
    if f.read_at(&mut first, offset + base).unwrap_or(0) == 12 && first == sync {
        return None;
    }
    let mut best: Option<(f64, Layout)> = None;
    for shift in 0..4u64 {
        for be in [motorola, !motorola] {
            let r: f64 = samples.iter().map(|b| roughness(&b[shift as usize..shift as usize + 16 * 1024], be)).sum::<f64>() / samples.len() as f64;
            if best.is_none_or(|(br, _)| r < br - 1e-9) {
                best = Some((r, Layout { big_endian: be, shift: base + shift }));
            }
        }
    }
    let (r, layout) = best?;
    (r < 1.0).then_some(layout)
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
        if is_cd_image(path) {
            let cue = load(path).ok_or_else(|| std::io::Error::other("unreadable cue sheet"))?;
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

#[cfg(test)]
mod sniff_tests {
    use super::*;

    fn tone(be: bool) -> Vec<u8> {
        let mut v = Vec::new();
        for i in 0..2352 * 200 / 4 {
            let x = ((i as f32 * 0.03).sin() * 12000.0 + (i as f32 * 0.11).sin() * 3000.0) as i16;
            for _ in 0..2 {
                v.extend(if be { x.to_be_bytes() } else { x.to_le_bytes() });
            }
        }
        v
    }

    #[test]
    fn layouts() {
        let dir = std::env::temp_dir().join(format!("tandem-sniff-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let len = 2352 * 200;
        let check = |name: &str, bytes: Vec<u8>, want: Option<(bool, u64)>| {
            let p = dir.join(name);
            std::fs::write(&p, bytes).unwrap();
            assert_eq!(sniff(&p, 0, len, false).map(|l| (l.big_endian, l.shift)), want, "{name}");
        };
        check("le.bin", tone(false), Some((false, 0)));
        check("be.bin", tone(true), Some((true, 0)));
        let mut shifted = vec![0u8];
        shifted.extend(tone(false));
        check("shift.bin", shifted, Some((false, 1)));
        let mut wav = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0".to_vec();
        wav.extend([0u8; 16]);
        wav.extend(b"data\0\0\0\0");
        wav.extend(tone(false));
        check("wav.bin", wav, Some((false, 44)));
        let mut seed = 12345u32;
        let noise: Vec<u8> = (0..len + 64)
            .map(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                (seed >> 24) as u8
            })
            .collect();
        check("noise.bin", noise, None);
        std::fs::remove_dir_all(&dir).ok();
    }
}
