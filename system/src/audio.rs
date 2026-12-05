//! System audio: a small real-time mixer on the host's output device.
//!
//! Plays sampled sounds (the boot chord) and synthesises the home screen's
//! navigation motifs: short synth notes in the boot chord's key (D major),
//! through a stereo ping-pong delay for space.

use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

/// A stereo, 48 kHz sampled sound, interleaved L/R.
#[derive(Clone)]
pub struct Sound(pub Arc<Vec<f32>>);

impl Sound {
    pub fn from_wav(bytes: &[u8]) -> Option<Sound> {
        let reader = hound::WavReader::new(std::io::Cursor::new(bytes)).ok()?;
        let spec = reader.spec();
        let scale = 1.0 / (1i64 << (spec.bits_per_sample - 1)) as f32;
        let samples: Vec<f32> = reader
            .into_samples::<i32>()
            .filter_map(Result::ok)
            .map(|s| s as f32 * scale)
            .collect();
        let stereo = if spec.channels == 1 {
            samples.iter().flat_map(|&s| [s, s]).collect()
        } else {
            samples
        };
        Some(Sound(Arc::new(stereo)))
    }
}

/// D major pentatonic, from D4 upwards (Hz).
pub const SCALE: [f32; 10] = [
    293.66, 329.63, 369.99, 440.00, 493.88, 587.33, 659.25, 739.99, 880.00, 987.77,
];

#[derive(Clone, Copy, Debug)]
pub enum Tone {
    /// Rounded synth pluck: category moves, selections.
    Pluck,
    /// Short, soft, airy tick: moving through a list.
    Tick,
    /// Muted low thud: unavailable or blocked.
    Thud,
}

enum Cmd {
    Play { sound: Sound, gain: f32 },
    Note { freq: f32, gain: f32, tone: Tone, delay: f32 },
    StopAll,
    /// Master volume and UI sound level, 0..1 each.
    Volume { master: f32, ui: f32 },
    /// Play a stream (CD audio, a DVD's soundtrack) until detached.
    Attach(Stream),
    Detach,
}

/// Audio fed by another thread: interleaved stereo frames at `rate`.
#[derive(Default)]
pub struct StreamBuf {
    pub frames: std::collections::VecDeque<[f32; 2]>,
    pub rate: f32,
    /// Frames played so far (for the player's position display).
    pub consumed: u64,
    pub paused: bool,
    pub gain: f32,
    /// Peak level of what was just played, for meters.
    pub level: [f32; 2],
    /// The last few thousand frames actually played (at the output rate,
    /// before volume), for visualisers.
    pub scope: std::collections::VecDeque<[f32; 2]>,
    /// The rate `scope` runs at: the output device's.
    pub scope_rate: f32,
}

/// Frames of recent playback a stream keeps for visualisers.
pub const SCOPE_FRAMES: usize = 4096;

pub type Stream = std::sync::Arc<std::sync::Mutex<StreamBuf>>;

pub fn new_stream(rate: f32) -> Stream {
    std::sync::Arc::new(std::sync::Mutex::new(StreamBuf { rate, gain: 1.0, ..Default::default() }))
}

#[derive(Clone)]
pub struct Audio {
    tx: Option<Sender<Cmd>>,
}

/// Keeps the host stream alive; drop it to stop audio.
pub struct AudioDevice {
    _stream: Option<cpal::Stream>,
}

impl Audio {
    /// Open the default output device. Falls back to silence if there is none.
    pub fn open() -> (Audio, AudioDevice) {
        match Self::try_open() {
            Ok((tx, stream)) => (Audio { tx: Some(tx) }, AudioDevice { _stream: Some(stream) }),
            Err(e) => {
                eprintln!("audio: no output device ({e}); running silent");
                (Audio { tx: None }, AudioDevice { _stream: None })
            }
        }
    }

    pub fn silent() -> Audio {
        Audio { tx: None }
    }

    /// A mixer with no device, run by hand: for headless sessions and tests.
    pub fn offline() -> (Audio, Offline) {
        let (tx, rx) = channel();
        (Audio { tx: Some(tx) }, Offline { mixer: Mixer::new(48_000.0, rx), buf: Vec::new() })
    }

    fn try_open() -> Result<(Sender<Cmd>, cpal::Stream), String> {
        let host = cpal::default_host();
        let device = host.default_output_device().ok_or("no default output device")?;
        let supported = device.default_output_config().map_err(|e| e.to_string())?;
        let format = supported.sample_format();
        let config: cpal::StreamConfig = supported.into();
        let rate = config.sample_rate as f32;
        let channels = config.channels as usize;
        let (tx, rx) = channel();
        let mut mixer = Mixer::new(rate, rx);
        let err = |e| eprintln!("audio stream error: {e}");
        let stream = match format {
            cpal::SampleFormat::F32 => device.build_output_stream(
                config,
                move |out: &mut [f32], _| mixer.fill(out, channels, |s| s),
                err,
                None,
            ),
            cpal::SampleFormat::I16 => device.build_output_stream(
                config,
                move |out: &mut [i16], _| {
                    mixer.fill(out, channels, |s| (s.clamp(-1.0, 1.0) * 32767.0) as i16)
                },
                err,
                None,
            ),
            other => return Err(format!("unsupported sample format {other:?}")),
        }
        .map_err(|e| e.to_string())?;
        stream.play().map_err(|e| e.to_string())?;
        Ok((tx, stream))
    }

    fn send(&self, cmd: Cmd) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(cmd);
        }
    }

    pub fn play(&self, sound: &Sound, gain: f32) {
        self.send(Cmd::Play { sound: sound.clone(), gain });
    }

    pub fn note(&self, freq: f32, gain: f32, tone: Tone) {
        self.note_after(freq, gain, tone, 0.0);
    }

    pub fn note_after(&self, freq: f32, gain: f32, tone: Tone, delay: f32) {
        self.send(Cmd::Note { freq, gain, tone, delay });
    }

    /// Set from the console's sound settings (0..=10 each).
    pub fn set_volume(&self, master: u8, ui: u8) {
        let curve = |v: u8| (v.min(10) as f32 / 10.0).powf(1.6);
        self.send(Cmd::Volume { master: curve(master), ui: curve(ui) });
    }

    pub fn attach(&self, stream: &Stream) {
        self.send(Cmd::Attach(stream.clone()));
    }

    pub fn detach(&self) {
        self.send(Cmd::Detach);
    }

    pub fn stop_all(&self) {
        self.send(Cmd::StopAll);
    }
}

pub struct Offline {
    mixer: Mixer,
    buf: Vec<f32>,
}

impl Offline {
    /// Mix `seconds` of audio and throw it away.
    pub fn run(&mut self, seconds: f32) {
        let n = (seconds * 48_000.0) as usize * 2;
        self.buf.resize(n, 0.0);
        self.mixer.fill(&mut self.buf, 2, |s| s);
    }
}

// --------------------------------------------------------------------------
// Mixer (runs on the audio thread)
// --------------------------------------------------------------------------

enum Voice {
    Sample { sound: Sound, pos: f64, step: f64, gain: f32 },
    Synth(Synth),
}

struct Synth {
    freq: f32,
    gain: f32,
    tone: Tone,
    wait: u32,
    t: u32,
    phases: [f32; 3],
    lp: [f32; 2],
}

impl Synth {
    fn done(&self, rate: f32) -> bool {
        let len = match self.tone {
            Tone::Pluck => 1.6,
            Tone::Tick => 0.5,
            Tone::Thud => 0.6,
        };
        self.t as f32 > len * rate
    }

    fn next(&mut self, rate: f32) -> (f32, f32) {
        if self.wait > 0 {
            self.wait -= 1;
            return (0.0, 0.0);
        }
        let time = self.t as f32 / rate;
        self.t += 1;
        let (attack, decay, cutoff0, cutoff1, detune) = match self.tone {
            Tone::Pluck => (0.004, 0.45, 4200.0, 700.0, 0.0035),
            Tone::Tick => (0.002, 0.09, 6500.0, 2500.0, 0.002),
            Tone::Thud => (0.003, 0.16, 900.0, 250.0, 0.006),
        };
        let env = (time / attack).min(1.0) * (-(time - attack).max(0.0) / decay).exp();
        let cutoff = cutoff1 + (cutoff0 - cutoff1) * (-time / (decay * 0.6)).exp();
        let a = 1.0 - (-std::f32::consts::TAU * cutoff / rate).exp();

        let f = self.freq;
        let saw = |p: f32| 2.0 * p - 1.0;
        for (i, ratio) in [1.0 - detune, 1.0 + detune, 0.5].iter().enumerate() {
            self.phases[i] = (self.phases[i] + f * ratio / rate).fract();
        }
        let sine = (self.phases[2] * std::f32::consts::TAU).sin();
        let l_in = saw(self.phases[0]) * 0.55 + sine * 0.45;
        let r_in = saw(self.phases[1]) * 0.55 + sine * 0.45;
        self.lp[0] += a * (l_in - self.lp[0]);
        self.lp[1] += a * (r_in - self.lp[1]);
        let g = env * self.gain;
        (self.lp[0] * g, self.lp[1] * g)
    }
}

struct Mixer {
    rate: f32,
    rx: Receiver<Cmd>,
    voices: Vec<Voice>,
    delay: Vec<[f32; 2]>,
    delay_pos: usize,
    master: f32,
    ui: f32,
    stream: Option<Stream>,
    /// Samples pulled from the stream: [0] is one before the current one.
    ring: std::collections::VecDeque<[f32; 2]>,
    /// Position between ring[1] and ring[2].
    frac: f64,
}

impl Mixer {
    fn new(rate: f32, rx: Receiver<Cmd>) -> Mixer {
        Mixer {
            rate,
            rx,
            voices: Vec::new(),
            delay: vec![[0.0; 2]; (rate * 0.27) as usize],
            delay_pos: 0,
            master: 1.0,
            ui: 1.0,
            stream: None,
            ring: std::collections::VecDeque::new(),
            frac: 0.0,
        }
    }

    fn fill<T: Copy>(&mut self, out: &mut [T], channels: usize, conv: impl Fn(f32) -> T) {
        while let Ok(cmd) = self.rx.try_recv() {
            match cmd {
                Cmd::Play { sound, gain } => self.voices.push(Voice::Sample {
                    sound,
                    pos: 0.0,
                    step: 48_000.0 / self.rate as f64,
                    gain,
                }),
                Cmd::Note { freq, gain, tone, delay } => self.voices.push(Voice::Synth(Synth {
                    freq,
                    gain,
                    tone,
                    wait: (delay * self.rate) as u32,
                    t: 0,
                    phases: [0.0, 0.37, 0.0],
                    lp: [0.0; 2],
                })),
                Cmd::StopAll => self.voices.clear(),
                Cmd::Volume { master, ui } => {
                    self.master = master;
                    self.ui = ui;
                }
                Cmd::Attach(st) => {
                    self.stream = Some(st);
                    self.ring.clear();
                    self.frac = 0.0;
                }
                Cmd::Detach => {
                    self.stream = None;
                    self.ring.clear();
                }
            }
        }
        let rate = self.rate;
        // Pull what this buffer needs from the stream, under one lock.
        let n_out = out.len() / channels.max(1);
        let mut step = 0.0f64;
        let mut stream_gain = 0.0f32;
        let mut playing = false;
        if let Some(st) = &self.stream {
            let mut g = st.lock().unwrap();
            if !g.paused {
                playing = true;
                step = g.rate as f64 / rate as f64;
                stream_gain = g.gain;
                let need = (n_out as f64 * step).ceil() as usize + 4;
                while self.ring.len() < need {
                    match g.frames.pop_front() {
                        Some(f) => self.ring.push_back(f),
                        None => break,
                    }
                }
            }
        }
        let mut consumed = 0u64;
        let mut peak = [0.0f32; 2];
        let mut scope: Vec<[f32; 2]> = Vec::new();
        for frame in out.chunks_mut(channels) {
            let (mut l, mut r) = (0.0f32, 0.0f32);
            if playing && self.ring.len() >= 4 {
                // 4-point cubic Hermite between ring[1] and ring[2].
                let t = self.frac as f32;
                let mut o = [0.0f32; 2];
                for c in 0..2 {
                    let (y0, y1, y2, y3) = (self.ring[0][c], self.ring[1][c], self.ring[2][c], self.ring[3][c]);
                    let c1 = 0.5 * (y2 - y0);
                    let c2 = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
                    let c3 = 0.5 * (y3 - y0) + 1.5 * (y1 - y2);
                    o[c] = ((c3 * t + c2) * t + c1) * t + y1;
                }
                l += o[0] * stream_gain;
                r += o[1] * stream_gain;
                peak[0] = peak[0].max(o[0].abs());
                peak[1] = peak[1].max(o[1].abs());
                scope.push(o);
                self.frac += step;
                while self.frac >= 1.0 && self.ring.len() >= 4 {
                    self.ring.pop_front();
                    self.frac -= 1.0;
                    consumed += 1;
                }
            }
            let (mut sl, mut sr) = (0.0f32, 0.0f32);
            for v in &mut self.voices {
                match v {
                    Voice::Sample { sound, pos, step, gain } => {
                        let i = *pos as usize;
                        let data = &sound.0;
                        if i * 2 + 3 < data.len() {
                            let fr = (*pos - i as f64) as f32;
                            l += (data[i * 2] * (1.0 - fr) + data[i * 2 + 2] * fr) * *gain;
                            r += (data[i * 2 + 1] * (1.0 - fr) + data[i * 2 + 3] * fr) * *gain;
                        }
                        *pos += *step;
                    }
                    Voice::Synth(s) => {
                        let (a, b) = s.next(rate);
                        sl += a;
                        sr += b;
                    }
                }
            }
            self.voices.retain(|v| match v {
                Voice::Sample { sound, pos, .. } => (*pos as usize) * 2 + 3 < sound.0.len(),
                Voice::Synth(s) => !s.done(rate),
            });

            // Ping-pong delay on the synth bus
            let d = self.delay[self.delay_pos];
            self.delay[self.delay_pos] = [sr * 0.6 + d[1] * 0.38, sl * 0.6 + d[0] * 0.38];
            self.delay_pos = (self.delay_pos + 1) % self.delay.len();
            l += (sl + d[0] * 0.32) * self.ui;
            r += (sr + d[1] * 0.32) * self.ui;

            let (l, r) = (soft_clip(l * self.master), soft_clip(r * self.master));
            for (c, slot) in frame.iter_mut().enumerate() {
                *slot = conv(if c % 2 == 0 { l } else { r });
            }
        }
        if let Some(st) = &self.stream {
            let mut g = st.lock().unwrap();
            g.consumed += consumed;
            g.level = [g.level[0] * 0.6 + peak[0] * 0.4, g.level[1] * 0.6 + peak[1] * 0.4];
            g.scope_rate = rate as f32;
            g.scope.extend(scope);
            let extra = g.scope.len().saturating_sub(SCOPE_FRAMES);
            g.scope.drain(..extra);
        }
    }
}

fn soft_clip(x: f32) -> f32 {
    if x.abs() < 0.8 {
        x
    } else {
        x.signum() * (0.8 + 0.2 * ((x.abs() - 0.8) / 0.2).tanh())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(cmds: Vec<Cmd>, seconds: f32) -> Vec<f32> {
        let (tx, rx) = channel();
        let mut m = Mixer::new(48_000.0, rx);
        for c in cmds {
            tx.send(c).unwrap();
        }
        let mut out = vec![0.0f32; (48_000.0 * seconds) as usize * 2];
        m.fill(&mut out, 2, |s| s);
        out
    }

    #[test]
    fn cd_stream_resamples_cleanly() {
        // 1 second of a 1 kHz tone at CD rate, played on a 48 kHz device.
        let st = new_stream(44_100.0);
        {
            let mut g = st.lock().unwrap();
            for i in 0..44_100 {
                let v = 0.5 * (i as f32 * 1000.0 * std::f32::consts::TAU / 44_100.0).sin();
                g.frames.push_back([v, v]);
            }
        }
        let out = render(vec![Cmd::Attach(st.clone())], 0.5);
        let consumed = st.lock().unwrap().consumed;
        assert!((consumed as i64 - 22_050).abs() < 10, "consumed {consumed}");
        let left: Vec<f32> = out.chunks(2).map(|f| f[0]).collect();
        assert!((peak(&left) - 0.5).abs() < 0.02, "peak {}", peak(&left));
        // Zero crossings: 1 kHz over 0.5 s is ~1000 rising crossings.
        let rising = left.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
        assert!((rising as i32 - 500).abs() <= 2, "rising crossings {rising}");
        // Compare with the ideal tone: error stays small.
        let err = left.iter().enumerate().skip(10).map(|(i, &v)| {
            // the interpolator runs one source sample behind
            let src = i as f64 * 44_100.0 / 48_000.0 + 1.0;
            let ideal = 0.5 * ((src * 1000.0 / 44_100.0 * std::f64::consts::TAU).sin() as f32);
            (v - ideal).abs()
        }).fold(0.0f32, f32::max);
        assert!(err < 0.01, "max error {err}");
    }

    fn peak(v: &[f32]) -> f32 {
        v.iter().fold(0.0, |a, &b| a.max(b.abs()))
    }

    #[test]
    fn boot_chord_plays_without_clipping() {
        let chord = Sound::from_wav(include_bytes!("../../branding/boot_chord.wav")).unwrap();
        assert!(chord.0.len() > 48_000 * 2 * 5, "chord should be over 5 s of stereo");
        let out = render(vec![Cmd::Play { sound: chord, gain: 0.85 }], 2.0);
        let p = peak(&out[48_000 * 2..]);
        assert!(p > 0.3 && p < 1.0, "peak after the hit was {p}");
    }

    #[test]
    fn navigation_notes_are_audible_and_decay() {
        for tone in [Tone::Pluck, Tone::Tick, Tone::Thud] {
            let out = render(vec![Cmd::Note { freq: SCALE[3], gain: 0.2, tone, delay: 0.0 }], 2.0);
            let start = peak(&out[..9_600]);
            let end = peak(&out[out.len() - 4_800..]);
            assert!(start > 0.02, "{tone:?} too quiet: {start}");
            assert!(start < 0.9, "{tone:?} too loud: {start}");
            assert!(end < start * 0.05, "{tone:?} did not decay: {end}");
        }
    }

    #[test]
    fn delayed_note_starts_late() {
        let out = render(vec![Cmd::Note { freq: SCALE[5], gain: 0.2, tone: Tone::Pluck, delay: 0.1 }], 0.3);
        assert!(peak(&out[..4_000 * 2]) == 0.0);
        assert!(peak(&out[5_000 * 2..]) > 0.02);
    }
}
