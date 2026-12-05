//! CD audio playback: a reader thread pulls sectors from Bay A at 1x speed
//! and keeps about two seconds buffered ahead of the mixer, like a real CD
//! transport. Tracks play back to back; the position shown comes from what
//! the mixer has actually played.

use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::audio::{new_stream, Audio, Stream};
use crate::drive::{self, Source, Track, SECTOR_FRAMES};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Repeat {
    Off,
    Disc,
    Track,
}

enum Ctl {
    Play(usize),
    Repeat(Repeat),
    Quit,
}

#[derive(Default)]
struct Shared {
    /// (frame index in the stream where a track starts, track index)
    marks: Vec<(u64, usize)>,
    /// Total frames pushed since the last Play.
    pushed: u64,
    finished: bool,
    error: Option<String>,
}

pub struct CdPlayer {
    pub tracks: Vec<Track>,
    stream: Stream,
    ctl: Sender<Ctl>,
    shared: Arc<Mutex<Shared>>,
    /// The system mixer it plays through; None inside a game, where the
    /// Chorus pulls the stream itself.
    audio: Option<Audio>,
    pub repeat: Repeat,
    started: bool,
    /// Track titles, when known (from the disc's files or an album lookup).
    pub titles: Vec<String>,
    /// Album and artist, when known.
    pub album: Option<(String, String)>,
    /// Cover art, and a counter that changes when it does.
    pub cover: Option<tiny_skia::Pixmap>,
    pub cover_gen: u32,
    /// An online lookup in progress (see cdinfo).
    lookup: Option<crate::cdinfo::Pending>,
    source: Source,
}

const BUFFER_FRAMES: usize = 44_100 * 2;
const CHUNK_SECTORS: u32 = 15;

impl CdPlayer {
    pub fn new(src: Source, tracks: Vec<Track>, audio: &Audio) -> CdPlayer {
        let info = drive::album_info(&src);
        let src_copy = src.clone();
        let cover = drive::audio_cover(&src).and_then(|c| crate::music::load_cover(&c, 256));
        let stream = new_stream(44_100.0);
        stream.lock().unwrap().gain = 0.9;
        let (tx, rx) = channel();
        let shared = Arc::new(Mutex::new(Shared::default()));
        let (st, sh, tr) = (stream.clone(), shared.clone(), tracks.clone());
        std::thread::Builder::new()
            .name("cd-audio".into())
            .spawn(move || reader(src, tr, st, sh, rx))
            .expect("cd audio thread");
        let mut p = CdPlayer { tracks, stream, ctl: tx, shared, audio: Some(audio.clone()), repeat: Repeat::Off, started: false, titles: Vec::new(), album: None, cover: None, cover_gen: 0, lookup: None, source: src_copy };
        p.set_info(info);
        p.set_cover(cover);
        p
    }

    pub fn set_cover(&mut self, c: Option<tiny_skia::Pixmap>) {
        if c.is_some() {
            self.cover = c;
            self.cover_gen += 1;
        }
    }

    /// Name the disc online, if its own files didn't (a real CD, or a cue
    /// sheet without titles).
    pub fn look_up_online(&mut self) {
        if self.album.is_some() && !self.titles.is_empty() && self.cover.is_some() {
            return;
        }
        if let Some(id) = crate::cdinfo::id_for(&self.source, &self.tracks) {
            self.lookup = Some(crate::cdinfo::look_up(id));
        }
    }

    /// What the disc's own files say (tags, cue sheet).
    pub fn set_info(&mut self, info: drive::AlbumInfo) {
        if !info.titles.is_empty() {
            self.titles = info.titles;
        }
        if let Some(album) = info.album {
            self.album = Some((album, info.artist.unwrap_or_default()));
        }
    }

    /// A player for a game's CD input: nothing is attached to the system
    /// mixer; the Chorus reads [`CdPlayer::stream`].
    pub fn for_game(src: Source, tracks: Vec<Track>) -> CdPlayer {
        let src_copy = src.clone();
        let stream = new_stream(44_100.0);
        let (tx, rx) = channel();
        let shared = Arc::new(Mutex::new(Shared::default()));
        let (st, sh, tr) = (stream.clone(), shared.clone(), tracks.clone());
        std::thread::Builder::new()
            .name("cd-audio".into())
            .spawn(move || reader(src, tr, st, sh, rx))
            .expect("cd audio thread");
        let mut p = CdPlayer { tracks, stream, ctl: tx, shared, audio: None, repeat: Repeat::Disc, started: false, titles: Vec::new(), album: None, cover: None, cover_gen: 0, lookup: None, source: src_copy };
        p.set_repeat(Repeat::Disc);
        p
    }

    pub fn stream(&self) -> Stream {
        self.stream.clone()
    }

    pub fn play(&mut self, track: usize) {
        if !self.started {
            if let Some(a) = &self.audio {
                a.attach(&self.stream);
            }
            self.started = true;
        }
        {
            let mut s = self.stream.lock().unwrap();
            s.frames.clear();
            s.consumed = 0;
            s.paused = false;
        }
        let _ = self.ctl.send(Ctl::Play(track));
    }

    pub fn set_repeat(&mut self, r: Repeat) {
        self.repeat = r;
        let _ = self.ctl.send(Ctl::Repeat(r));
    }

    pub fn toggle_pause(&mut self) {
        if !self.started {
            self.play(0);
            return;
        }
        let mut s = self.stream.lock().unwrap();
        s.paused = !s.paused;
    }

    pub fn stop(&mut self) {
        if self.started {
            if let Some(a) = &self.audio {
                a.detach();
            }
            self.started = false;
        }
        let _ = self.ctl.send(Ctl::Play(usize::MAX));
        let mut s = self.stream.lock().unwrap();
        s.frames.clear();
        s.consumed = 0;
    }

    pub fn playing(&self) -> bool {
        self.started && !self.shared.lock().unwrap().finished
    }

    pub fn paused(&self) -> bool {
        self.started && self.stream.lock().unwrap().paused
    }

    /// (track index, seconds into it), from what has actually been heard.
    pub fn position(&self) -> Option<(usize, f32)> {
        if !self.started {
            return None;
        }
        let consumed = self.stream.lock().unwrap().consumed;
        let sh = self.shared.lock().unwrap();
        let (start, track) = sh.marks.iter().rev().find(|m| m.0 <= consumed).copied().or(sh.marks.first().copied())?;
        Some((track, consumed.saturating_sub(start) as f32 / 44_100.0))
    }

    pub fn levels(&self) -> [f32; 2] {
        if self.paused() {
            return [0.0; 2];
        }
        self.stream.lock().unwrap().level
    }

    pub fn title(&self, track: usize) -> Option<String> {
        self.titles.get(track).filter(|t| !t.is_empty()).cloned()
    }

    /// The most recently played frames and their rate, for visualisers
    /// (empty while stopped or paused).
    pub fn scope(&self) -> (Vec<[f32; 2]>, f32) {
        if !self.playing() || self.paused() {
            return (Vec::new(), 0.0);
        }
        let s = self.stream.lock().unwrap();
        (s.scope.iter().copied().collect(), s.scope_rate)
    }

    pub fn error(&self) -> Option<String> {
        self.shared.lock().unwrap().error.clone()
    }

    /// After the last track: stop cleanly.
    pub fn tick(&mut self) {
        let answer = self.lookup.as_ref().and_then(|l| l.lock().unwrap().take());
        if let Some(found) = answer {
            self.lookup = None;
            if let Some(f) = found {
                // what the disc says for itself wins over the lookup
                if self.titles.is_empty() && f.titles.len() == self.tracks.len() {
                    self.titles = f.titles;
                }
                if self.album.is_none() {
                    self.album = Some((f.album, f.artist));
                }
                if self.cover.is_none() {
                    let c = f.cover.as_deref().and_then(|b| crate::music::load_image(b, 256));
                    self.set_cover(c);
                }
            }
        }
        let done = {
            let sh = self.shared.lock().unwrap();
            sh.finished && self.stream.lock().unwrap().frames.is_empty()
        };
        if done && self.started {
            self.stop();
        }
    }
}

impl Drop for CdPlayer {
    fn drop(&mut self) {
        if self.started {
            if let Some(a) = &self.audio {
                a.detach();
            }
        }
        let _ = self.ctl.send(Ctl::Quit);
    }
}

/// Reads audio for one track, chunk by chunk.
enum TrackReader {
    Device { file: std::fs::File, next: u32, end: u32 },
    /// Raw CD sectors in a .bin (from a cue sheet).
    Bin { file: std::fs::File, pos: u64, end: u64, be: bool },
    Wav { samples: Vec<[f32; 2]>, pos: usize },
}

fn open_track(src: &Source, tracks: &[Track], i: usize) -> Result<TrackReader, String> {
    let t = &tracks[i];
    match src {
        Source::Device(p) => {
            let file = drive::open_for_audio(p).map_err(|e| e.to_string())?;
            Ok(TrackReader::Device { file, next: t.start, end: t.start + t.sectors })
        }
        Source::Folder(p) => {
            let files = crate::music::folder_tracks(p);
            let path: PathBuf = files.get(i).cloned().ok_or("track missing")?;
            Ok(TrackReader::Wav { samples: crate::music::decode(&path)?, pos: 0 })
        }
        Source::Image(p) if crate::cue::is_cd_image(p) => {
            let cue = crate::cue::load(p).ok_or("Unreadable cue sheet")?;
            let ct = cue.tracks.iter().find(|c| c.lba == t.start && c.audio).ok_or("track missing")?;
            if crate::music::is_music(&ct.file) {
                // one FLAC/WAV for the whole disc: cut this track out of it
                let all = crate::music::decode(&ct.file)?;
                let a = (ct.offset / 2352 * SECTOR_FRAMES as u64) as usize;
                let b = (a + (ct.sectors * SECTOR_FRAMES) as usize).min(all.len());
                return Ok(TrackReader::Wav { samples: all.get(a.min(b)..b).unwrap_or(&[]).to_vec(), pos: 0 });
            }
            let len = ct.sectors as u64 * 2352;
            // Never play noise: a track that doesn't read as audio is refused.
            let layout = crate::cue::sniff(&ct.file, ct.offset, len, ct.motorola).ok_or("Not an audio track")?;
            let file = std::fs::File::open(&ct.file).map_err(|e| e.to_string())?;
            let pos = ct.offset + layout.shift;
            Ok(TrackReader::Bin { file, pos, end: pos + len, be: layout.big_endian })
        }
        Source::Image(_) => Err("Audio tracks can't be read from a disc image".into()),
    }
}

impl TrackReader {
    /// Next chunk of frames, or None at the end of the track.
    fn next(&mut self) -> Option<Result<Vec<[f32; 2]>, String>> {
        match self {
            TrackReader::Device { file, next, end } => {
                if *next >= *end {
                    return None;
                }
                let n = CHUNK_SECTORS.min(*end - *next);
                let mut raw = Vec::with_capacity((n * SECTOR_FRAMES * 2) as usize);
                if !drive::read_audio_sectors(file, *next, n, &mut raw) {
                    // A scratch: skip the chunk with silence, as a real player would.
                    *next += n;
                    return Some(Err("Read error".into()));
                }
                *next += n;
                Some(Ok(raw.chunks_exact(2).map(|s| [s[0] as f32 / 32768.0, s[1] as f32 / 32768.0]).collect()))
            }
            TrackReader::Bin { file, pos, end, be } => {
                use std::os::unix::fs::FileExt;
                if *pos >= *end {
                    return None;
                }
                let n = (CHUNK_SECTORS as u64 * 2352).min(*end - *pos) as usize;
                let mut raw = vec![0u8; n];
                // the tail of a shifted track may run just past the file's end
                let ok = file.read_at(&mut raw, *pos).is_ok_and(|got| got > 0);
                *pos += n as u64;
                if !ok {
                    return Some(Err("Read error".into()));
                }
                Some(Ok(raw
                    .chunks_exact(4)
                    .map(|b| {
                        let s = |x: u8, y: u8| (if *be { i16::from_be_bytes([x, y]) } else { i16::from_le_bytes([x, y]) }) as f32 / 32768.0;
                        [s(b[0], b[1]), s(b[2], b[3])]
                    })
                    .collect()))
            }
            TrackReader::Wav { samples, pos } => {
                if *pos >= samples.len() {
                    return None;
                }
                let n = (CHUNK_SECTORS * SECTOR_FRAMES) as usize;
                let end = (*pos + n).min(samples.len());
                let out = samples[*pos..end].to_vec();
                *pos = end;
                Some(Ok(out))
            }
        }
    }
}

fn reader(src: Source, tracks: Vec<Track>, stream: Stream, shared: Arc<Mutex<Shared>>, rx: Receiver<Ctl>) {
    let mut current: Option<(usize, TrackReader)> = None;
    let mut repeat = Repeat::Off;
    loop {
        let wait = if current.is_some() { Duration::from_millis(15) } else { Duration::from_millis(200) };
        match rx.recv_timeout(wait) {
            Ok(Ctl::Quit) | Err(RecvTimeoutError::Disconnected) => return,
            Ok(Ctl::Repeat(r)) => repeat = r,
            Ok(Ctl::Play(i)) => {
                let mut sh = shared.lock().unwrap();
                sh.marks.clear();
                sh.pushed = 0;
                sh.finished = false;
                sh.error = None;
                current = None;
                if i < tracks.len() {
                    match open_track(&src, &tracks, i) {
                        Ok(r) => {
                            sh.marks.push((0, i));
                            current = Some((i, r));
                        }
                        Err(e) => {
                            sh.error = Some(e);
                            sh.finished = true;
                        }
                    }
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
        // Keep the buffer topped up at about 1x speed.
        while let Some((i, r)) = &mut current {
            if stream.lock().unwrap().frames.len() >= BUFFER_FRAMES {
                break;
            }
            match r.next() {
                Some(Ok(chunk)) => {
                    let n = chunk.len() as u64;
                    stream.lock().unwrap().frames.extend(chunk);
                    shared.lock().unwrap().pushed += n;
                }
                Some(Err(e)) => {
                    let silence = vec![[0.0f32; 2]; (CHUNK_SECTORS * SECTOR_FRAMES) as usize];
                    stream.lock().unwrap().frames.extend(silence);
                    let mut sh = shared.lock().unwrap();
                    sh.pushed += (CHUNK_SECTORS * SECTOR_FRAMES) as u64;
                    sh.error = Some(e);
                }
                None => {
                    // Next track, gapless.
                    let next = match repeat {
                        Repeat::Track => Some(*i),
                        _ if *i + 1 < tracks.len() => Some(*i + 1),
                        Repeat::Disc => Some(0),
                        _ => None,
                    };
                    let mut sh = shared.lock().unwrap();
                    match next.and_then(|n| open_track(&src, &tracks, n).ok().map(|r| (n, r))) {
                        Some((n, r)) => {
                            let at = sh.pushed;
                            sh.marks.push((at, n));
                            current = Some((n, r));
                        }
                        None => {
                            sh.finished = true;
                            current = None;
                        }
                    }
                }
            }
        }
    }
}
