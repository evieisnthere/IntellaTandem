//! DVD-Video playback and the DVD player screen.
//!
//! The Tandem decodes MPEG-2 in hardware; the simulator stands in for that
//! decoder with the host's `ffmpeg`. The main feature (the title set with the
//! most video) is read straight from the disc (drive, image or folder) and
//! fed to ffmpeg, which returns 640x480 frames (16:9 discs letterboxed, as on
//! a 4:3 TV) and 48 kHz stereo. The audio clock drives the picture.
//!
//! Discs protected with CSS can't be decoded this way; the player says so.

use std::fs::File;
use std::io::{Read, Write};
use std::os::unix::fs::FileExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, Receiver};
use std::sync::Arc;

use tiny_skia::Pixmap;

use crate::audio::{new_stream, Audio, Stream};
use crate::cdscreen::mmss;
use crate::drive::{iso_dir, iso_root, IsoEntry, Source};
use crate::gfx::{self, fill_rounded, Align, Rgba, Text, Weight, H, W};
use crate::input::Action;
use crate::ui::{self, smooth};

const FPS: f32 = 30.0;

/// One piece of the main feature: `len` bytes at `offset` in `file`.
#[derive(Clone, Debug)]
struct Extent {
    file: PathBuf,
    offset: u64,
    len: u64,
}

struct Title {
    extents: Vec<Extent>,
    bytes: u64,
    /// From the IFO, if it could be read.
    seconds: Option<f32>,
}

fn vob_set(name: &str) -> Option<(u32, u32)> {
    // VTS_tt_n.VOB: title set tt, part n (0 is the menu)
    let n = name.to_ascii_uppercase();
    let rest = n.strip_prefix("VTS_")?.strip_suffix(".VOB")?;
    let (t, p) = rest.split_once('_')?;
    Some((t.parse().ok()?, p.parse().ok()?))
}

fn bcd(b: u8) -> u32 {
    (b >> 4) as u32 * 10 + (b & 0x0F) as u32
}

/// Playback time of the first program chain in a VTS IFO.
fn ifo_seconds(ifo: &[u8]) -> Option<f32> {
    let sector = u32::from_be_bytes(ifo.get(0xCC..0xD0)?.try_into().ok()?) as usize * 2048;
    let pgci = ifo.get(sector..)?;
    let first = u32::from_be_bytes(pgci.get(12..16)?.try_into().ok()?) as usize;
    let pgc = pgci.get(first..)?;
    let t = pgc.get(4..8)?;
    Some((bcd(t[0]) * 3600 + bcd(t[1]) * 60 + bcd(t[2])) as f32)
}

/// Find the main feature on a disc.
fn find_title(src: &Source) -> Result<Title, String> {
    let mut sets: std::collections::BTreeMap<u32, Vec<(u32, Extent)>> = Default::default();
    let mut ifos: std::collections::BTreeMap<u32, Vec<u8>> = Default::default();
    match src {
        Source::Folder(p) => {
            let dir = p.join("VIDEO_TS");
            for e in std::fs::read_dir(&dir).map_err(|e| e.to_string())?.flatten() {
                let name = e.file_name().to_string_lossy().to_string();
                if let Some((t, n)) = vob_set(&name).filter(|s| s.1 > 0) {
                    let len = e.metadata().map(|m| m.len()).unwrap_or(0);
                    sets.entry(t).or_default().push((n, Extent { file: e.path(), offset: 0, len }));
                } else if name.to_ascii_uppercase().ends_with("_0.IFO") {
                    if let (Some(t), Ok(b)) = (name.get(4..6).and_then(|s| s.parse().ok()), std::fs::read(e.path())) {
                        ifos.insert(t, b);
                    }
                }
            }
        }
        Source::Image(p) | Source::Device(p) => {
            let f = File::open(p).map_err(|e| e.to_string())?;
            let read = |lba: u32, buf: &mut [u8]| f.read_exact_at(buf, lba as u64 * 2048).is_ok();
            let (_, lba, size) = iso_root(&read).ok_or("Can't read the disc's file system")?;
            let vts: IsoEntry = iso_dir(&read, lba, size)
                .into_iter()
                .find(|e| e.dir && e.name.eq_ignore_ascii_case("VIDEO_TS"))
                .ok_or("No VIDEO_TS folder")?;
            for e in iso_dir(&read, vts.lba, vts.size) {
                if let Some((t, n)) = vob_set(&e.name).filter(|s| s.1 > 0) {
                    sets.entry(t).or_default().push((n, Extent { file: p.clone(), offset: e.lba as u64 * 2048, len: e.size as u64 }));
                } else if e.name.to_ascii_uppercase().ends_with("_0.IFO") {
                    if let Some(t) = e.name.get(4..6).and_then(|s| s.parse().ok()) {
                        if let Some(b) = crate::drive::iso_read_file(&read, &e, 1 << 20) {
                            ifos.insert(t, b);
                        }
                    }
                }
            }
        }
    }
    let (set, mut parts) = sets
        .into_iter()
        .max_by_key(|(_, v)| v.iter().map(|(_, e)| e.len).sum::<u64>())
        .ok_or("No video on this disc")?;
    parts.sort_by_key(|(n, _)| *n);
    let extents: Vec<Extent> = parts.into_iter().map(|(_, e)| e).collect();
    let bytes = extents.iter().map(|e| e.len).sum();
    Ok(Title { extents, bytes, seconds: ifos.get(&set).and_then(|b| ifo_seconds(b)) })
}

struct Decoder {
    child: Child,
    stop: Arc<AtomicBool>,
    frames: Receiver<Vec<u8>>,
    fifo: PathBuf,
}

impl Drop for Decoder {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_file(&self.fifo);
    }
}

fn start_decoder(title: &Title, from_byte: u64, stream: &Stream) -> Result<Decoder, String> {
    let fifo = std::env::temp_dir().join(format!("tandem-dvd-audio-{}-{}", std::process::id(), from_byte));
    let _ = std::fs::remove_file(&fifo);
    let c = std::ffi::CString::new(fifo.to_string_lossy().as_bytes()).map_err(|e| e.to_string())?;
    // SAFETY: mkfifo with a valid C string path.
    if unsafe { libc::mkfifo(c.as_ptr(), 0o600) } != 0 {
        return Err("Couldn't create the audio pipe".into());
    }
    let vf = format!("scale={W}:{H}:force_original_aspect_ratio=decrease,pad={W}:{H}:(ow-iw)/2:(oh-ih)/2,setsar=1,fps={FPS}");
    let mut child = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-fflags", "+genpts", "-f", "mpeg", "-i", "pipe:0"])
        .args(["-map", "0:v:0", "-vf", &vf, "-pix_fmt", "rgba", "-f", "rawvideo", "pipe:1"])
        .args(["-map", "0:a:0?", "-ac", "2", "-ar", "48000", "-f", "s16le", "-y"])
        .arg(&fifo)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "The DVD decoder (ffmpeg) isn't installed on this computer".to_string())?;
    let stop = Arc::new(AtomicBool::new(false));

    // Feed the disc's bytes in.
    let mut stdin = child.stdin.take().unwrap();
    let extents = title.extents.clone();
    let st = stop.clone();
    std::thread::spawn(move || {
        let mut skip = from_byte;
        let mut buf = vec![0u8; 64 * 2048];
        for e in extents {
            if skip >= e.len {
                skip -= e.len;
                continue;
            }
            let Ok(f) = File::open(&e.file) else { return };
            let mut pos = skip - skip % 2048;
            skip = 0;
            while pos < e.len {
                if st.load(Ordering::Relaxed) {
                    return;
                }
                let n = ((e.len - pos) as usize).min(buf.len());
                if f.read_exact_at(&mut buf[..n], e.offset + pos).is_err() || stdin.write_all(&buf[..n]).is_err() {
                    return;
                }
                pos += n as u64;
            }
        }
    });

    // Video frames out (a few frames of backpressure).
    let (tx, rx) = sync_channel::<Vec<u8>>(6);
    let mut stdout = child.stdout.take().unwrap();
    std::thread::spawn(move || loop {
        let mut frame = vec![0u8; (W * H * 4) as usize];
        if stdout.read_exact(&mut frame).is_err() || tx.send(frame).is_err() {
            return;
        }
    });

    // Audio out through the fifo into the mixer.
    let (fp, st, stop2) = (fifo.clone(), stream.clone(), stop.clone());
    std::thread::spawn(move || {
        let Ok(mut f) = File::open(&fp) else { return };
        let mut buf = vec![0u8; 4096 * 4];
        loop {
            if stop2.load(Ordering::Relaxed) {
                return;
            }
            // Don't run more than a few seconds ahead.
            if st.lock().unwrap().frames.len() > 48_000 * 3 {
                std::thread::sleep(std::time::Duration::from_millis(20));
                continue;
            }
            match f.read(&mut buf) {
                Ok(0) | Err(_) => return,
                Ok(n) => {
                    let mut g = st.lock().unwrap();
                    for s in buf[..n - n % 4].chunks_exact(4) {
                        let l = i16::from_le_bytes([s[0], s[1]]) as f32 / 32768.0;
                        let r = i16::from_le_bytes([s[2], s[3]]) as f32 / 32768.0;
                        g.frames.push_back([l, r]);
                    }
                }
            }
        }
    });
    Ok(Decoder { child, stop, frames: rx, fifo })
}

pub struct DvdScreen {
    label: String,
    title: Option<Title>,
    decoder: Option<Decoder>,
    stream: Stream,
    audio: Audio,
    frame: Pixmap,
    frames_shown: u64,
    /// Seconds into the feature where the current decode started.
    start_secs: f32,
    error: Option<String>,
    osd: f32,
    t: f32,
    since_start: f32,
    pub closed: bool,
}

impl DvdScreen {
    pub fn new(src: &Source, label: &str, audio: &Audio) -> DvdScreen {
        let stream = new_stream(48_000.0);
        let mut s = DvdScreen {
            label: label.into(),
            title: None,
            decoder: None,
            stream,
            audio: audio.clone(),
            frame: Pixmap::new(W, H).unwrap(),
            frames_shown: 0,
            start_secs: 0.0,
            error: None,
            osd: 4.0,
            t: 0.0,
            since_start: 0.0,
            closed: false,
        };
        match find_title(src) {
            Ok(t) => {
                s.title = Some(t);
                s.seek_to(0.0);
            }
            Err(e) => s.error = Some(e),
        }
        s
    }

    fn duration(&self) -> f32 {
        let t = self.title.as_ref();
        // Fall back to a typical DVD bitrate (~5 Mbit/s) when the IFO has no time.
        t.and_then(|t| t.seconds).unwrap_or_else(|| t.map(|t| t.bytes as f32 / 625_000.0).unwrap_or(0.0))
    }

    fn position(&self) -> f32 {
        self.start_secs + self.stream.lock().unwrap().consumed as f32 / 48_000.0
    }

    fn seek_to(&mut self, secs: f32) {
        let Some(title) = &self.title else { return };
        let dur = self.duration().max(1.0);
        let secs = secs.clamp(0.0, dur - 1.0);
        let byte = (secs / dur * title.bytes as f32) as u64;
        self.decoder = None;
        {
            let mut g = self.stream.lock().unwrap();
            g.frames.clear();
            g.consumed = 0;
            g.paused = false;
        }
        match start_decoder(title, byte, &self.stream) {
            Ok(d) => {
                self.decoder = Some(d);
                self.audio.attach(&self.stream);
                self.start_secs = secs;
                self.frames_shown = 0;
                self.since_start = 0.0;
            }
            Err(e) => self.error = Some(e),
        }
    }

    pub fn tick(&mut self, dt: f32) {
        self.t += dt;
        self.osd = (self.osd - dt).max(0.0);
        let paused = self.stream.lock().unwrap().paused;
        if !paused {
            self.since_start += dt;
        }
        let Some(d) = &self.decoder else { return };
        // Show the frame the audio clock has reached (or keep going on the
        // wall clock when the disc has no sound).
        let consumed = self.stream.lock().unwrap().consumed;
        let clock = if consumed > 0 { consumed as f32 / 48_000.0 } else if paused { self.frames_shown as f32 / FPS } else { self.since_start };
        let want = (clock * FPS) as u64;
        while self.frames_shown <= want {
            match d.frames.try_recv() {
                Ok(f) => {
                    self.frame.data_mut().copy_from_slice(&f);
                    self.frames_shown += 1;
                }
                Err(_) => break,
            }
        }
        if self.frames_shown == 0 && self.since_start > 6.0 && self.error.is_none() {
            self.error = Some("This DVD can't be played: it may be copy-protected (CSS)".into());
        }
    }

    pub fn handle(&mut self, a: Action, audio: &Audio) {
        self.osd = 3.0;
        match a {
            Action::Confirm | Action::Start | Action::Click(..) => {
                let mut g = self.stream.lock().unwrap();
                g.paused = !g.paused;
                ui::tick(audio, 2);
            }
            Action::Left | Action::Right => {
                let step = if a == Action::Right { 30.0 } else { -30.0 };
                let p = self.position();
                self.seek_to(p + step);
                ui::tick(audio, 4);
            }
            Action::Up | Action::Down => {
                let step = if a == Action::Up { 300.0 } else { -300.0 };
                let p = self.position();
                self.seek_to(p + step);
                ui::tick(audio, 6);
            }
            Action::Back => {
                ui::close_sound(audio);
                self.stop();
                self.closed = true;
            }
            _ => {}
        }
    }

    pub fn stop(&mut self) {
        self.decoder = None;
        self.audio.detach();
    }

    pub fn draw(&self, pix: &mut Pixmap, text: &mut Text) {
        pix.data_mut().copy_from_slice(self.frame.data());
        if self.frames_shown == 0 {
            pix.fill(tiny_skia::Color::BLACK);
            if self.error.is_none() {
                let a = 0.4 + 0.3 * (self.t * 3.0).sin();
                text.draw(pix, Weight::Regular, "Reading disc…", 14.0, 320.0, 244.0, Rgba::WHITE.alpha(a), Align::Center);
            }
        }
        if let Some(e) = &self.error {
            fill_rounded(pix, 90.0, 200.0, 460.0, 70.0, 10.0, Rgba(10, 12, 20, 230));
            text.draw(pix, Weight::SemiBold, "DVD Player", 16.0, 112.0, 228.0, Rgba::WHITE, Align::Left);
            text.draw(pix, Weight::Regular, e, 13.0, 112.0, 252.0, Rgba(220, 226, 236, 255), Align::Left);
            ui::hints_at(pix, text, &[("II", "Back")], 1.0);
            return;
        }
        let paused = self.stream.lock().unwrap().paused;
        let a = if paused { 1.0 } else { smooth(self.osd / 0.4) };
        if a <= 0.01 {
            return;
        }
        // On-screen display, bottom of the picture.
        fill_rounded(pix, 40.0, 380.0, 560.0, 64.0, 10.0, Rgba(6, 8, 14, 200).alpha(a));
        text.draw(pix, Weight::SemiBold, &self.label, 14.0, 60.0, 404.0, Rgba::WHITE.alpha(a), Align::Left);
        let status = if paused { "Paused" } else { "Playing" };
        text.draw(pix, Weight::Regular, status, 12.0, 580.0, 404.0, Rgba::WHITE.alpha(0.7 * a), Align::Right);
        let dur = self.duration();
        let pos = self.position();
        let frac = if dur > 0.0 { (pos / dur).clamp(0.0, 1.0) } else { 0.0 };
        gfx::fill_rect(pix, 60.0, 418.0, 520.0, 3.0, Rgba::WHITE.alpha(0.25 * a));
        gfx::fill_rect(pix, 60.0, 418.0, 520.0 * frac, 3.0, Rgba::WHITE.alpha(0.9 * a));
        text.draw(pix, Weight::Regular, &hms(pos), 11.0, 60.0, 436.0, Rgba::WHITE.alpha(0.8 * a), Align::Left);
        text.draw(pix, Weight::Regular, &hms(dur), 11.0, 580.0, 436.0, Rgba::WHITE.alpha(0.8 * a), Align::Right);
        text.draw(pix, Weight::Regular, "I pause   ←→ 30 s   ↑↓ 5 min   II stop", 11.0, 320.0, 436.0,
                  Rgba::WHITE.alpha(0.55 * a), Align::Center);
    }
}

fn hms(secs: f32) -> String {
    let s = secs.max(0.0) as u32;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        mmss(secs)
    }
}

impl Drop for DvdScreen {
    fn drop(&mut self) {
        self.stop();
    }
}
