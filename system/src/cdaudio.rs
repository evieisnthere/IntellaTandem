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
}

const BUFFER_FRAMES: usize = 44_100 * 2;
const CHUNK_SECTORS: u32 = 15;

impl CdPlayer {
    pub fn new(src: Source, tracks: Vec<Track>, audio: &Audio) -> CdPlayer {
        let stream = new_stream(44_100.0);
        stream.lock().unwrap().gain = 0.9;
        let (tx, rx) = channel();
        let shared = Arc::new(Mutex::new(Shared::default()));
        let (st, sh, tr) = (stream.clone(), shared.clone(), tracks.clone());
        std::thread::Builder::new()
            .name("cd-audio".into())
            .spawn(move || reader(src, tr, st, sh, rx))
            .expect("cd audio thread");
        CdPlayer { tracks, stream, ctl: tx, shared, audio: Some(audio.clone()), repeat: Repeat::Off, started: false, titles: Vec::new(), album: None }
    }

    /// A player for a game's CD input: nothing is attached to the system
    /// mixer; the Chorus reads [`CdPlayer::stream`].
    pub fn for_game(src: Source, tracks: Vec<Track>) -> CdPlayer {
        let stream = new_stream(44_100.0);
        let (tx, rx) = channel();
        let shared = Arc::new(Mutex::new(Shared::default()));
        let (st, sh, tr) = (stream.clone(), shared.clone(), tracks.clone());
        std::thread::Builder::new()
            .name("cd-audio".into())
            .spawn(move || reader(src, tr, st, sh, rx))
            .expect("cd audio thread");
        let mut p = CdPlayer { tracks, stream, ctl: tx, shared, audio: None, repeat: Repeat::Disc, started: false, titles: Vec::new(), album: None };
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
            let wavs = drive::folder_wavs(p);
            let path: PathBuf = wavs.get(i).cloned().ok_or("track missing")?;
            Ok(TrackReader::Wav { samples: load_wav(&path)?, pos: 0 })
        }
        Source::Image(_) => Err("Audio tracks can't be read from a disc image".into()),
    }
}

/// A WAV file as 44.1 kHz stereo floats.
fn load_wav(path: &std::path::Path) -> Result<Vec<[f32; 2]>, String> {
    let mut r = hound::WavReader::open(path).map_err(|e| e.to_string())?;
    let spec = r.spec();
    let ch = spec.channels.max(1) as usize;
    let raw: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => r.samples::<f32>().map(|s| s.unwrap_or(0.0)).collect(),
        hound::SampleFormat::Int => {
            let scale = 1.0 / (1i64 << (spec.bits_per_sample - 1)) as f32;
            r.samples::<i32>().map(|s| s.unwrap_or(0) as f32 * scale).collect()
        }
    };
    let frames: Vec<[f32; 2]> = raw.chunks(ch).map(|f| [f[0], if ch > 1 { f[1] } else { f[0] }]).collect();
    if spec.sample_rate == 44_100 || frames.is_empty() {
        return Ok(frames);
    }
    let step = spec.sample_rate as f64 / 44_100.0;
    let n = (frames.len() as f64 / step) as usize;
    Ok((0..n)
        .map(|i| {
            let x = i as f64 * step;
            let j = x as usize;
            let f = (x - j as f64) as f32;
            let a = frames[j];
            let b = frames[(j + 1).min(frames.len() - 1)];
            [a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f]
        })
        .collect())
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
