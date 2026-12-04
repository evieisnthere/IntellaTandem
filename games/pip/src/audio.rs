//! Sound: each area's music streams from the disc through the Conduit into
//! a two-chunk ADPCM ring one Chorus voice loops over (switching areas
//! fades out, then streams the next song). Effects are PCM, loaded at boot.

use tandem::disc::{self, DmaBuf, Status};
use tandem::sound::{self, Sample};

const RATE: u32 = 22_050;
const CHUNK_SAMPLES: u32 = 1024 * 64;
const CHUNK_BYTES: usize = 1024 * tandem::lumen::snd::ADPCM_BLOCK_BYTES;
const MUSIC_CHANNEL: u32 = 2;

const V_MUSIC: u32 = 0;
const V_HOVER: u32 = 1;
const V_LASER: u32 = 2;
/// One-shot effects rotate over these voices.
const V_FX: u32 = 4;
const FX_VOICES: u32 = 8;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fx {
    Jump,
    Land,
    Bit,
    Spin,
    Pop,
    Hurt,
    Chime,
    Fanfare,
    Beep,
    Select,
    Boing,
    Warp,
    Thunk,
}

const FX_FILES: [(&str, Fx, f32); 13] = [
    ("JUMP", Fx::Jump, 0.45),
    ("LAND", Fx::Land, 0.5),
    ("BIT", Fx::Bit, 0.4),
    ("SPIN", Fx::Spin, 0.45),
    ("POP", Fx::Pop, 0.6),
    ("HURT", Fx::Hurt, 0.6),
    ("CHIME", Fx::Chime, 0.7),
    ("FANFARE", Fx::Fanfare, 0.8),
    ("BEEP", Fx::Beep, 0.4),
    ("SELECT", Fx::Select, 0.5),
    ("BOING", Fx::Boing, 0.6),
    ("WARP", Fx::Warp, 0.6),
    ("THUNK", Fx::Thunk, 0.6),
];

struct Music {
    file: Option<disc::File>,
    /// The song asked for, waiting for the old one to fade out.
    next: Option<&'static str>,
    current: &'static str,
    ring: DmaBuf,
    chunks: u32,
    held: [u32; 2],
    loading: Option<(usize, u32)>,
    playing: bool,
    volume: f32,
    target: f32,
    /// Samples played in earlier loops of the ring (for the beat clock).
    base: u64,
    last_pos: u32,
}

pub struct Audio {
    music: Music,
    fx: Vec<(Fx, Sample, f32)>,
    hover: Sample,
    laser: Sample,
    next_voice: u32,
    hover_on: bool,
    laser_on: bool,
    bit_pitch: f32,
    bit_timer: f32,
}

fn pcm(bytes: Vec<u8>) -> Sample {
    Sample { data: bytes, format: tandem::lumen::snd::PCM16, rate: RATE }
}

impl Audio {
    pub fn new(mut load: impl FnMut(&str) -> Vec<u8>) -> Audio {
        let fx = FX_FILES.iter().map(|(n, f, v)| (*f, pcm(load(&format!("SND/{}.LZ", n))), *v)).collect();
        Audio {
            music: Music {
                file: None,
                next: None,
                current: "",
                ring: DmaBuf::new(CHUNK_BYTES * 2),
                chunks: 0,
                held: [u32::MAX; 2],
                loading: None,
                playing: false,
                volume: 0.0,
                target: 0.0,
                base: 0,
                last_pos: 0,
            },
            fx,
            hover: pcm(load("SND/HOVER.LZ")),
            laser: pcm(load("SND/LASER.LZ")),
            next_voice: 0,
            hover_on: false,
            laser_on: false,
            bit_pitch: 1.0,
            bit_timer: 0.0,
        }
    }

    pub fn play(&mut self, f: Fx) {
        self.play_pitched(f, 1.0);
    }

    pub fn play_pitched(&mut self, f: Fx, pitch: f32) {
        let Some((_, s, vol)) = self.fx.iter().find(|e| e.0 == f) else { return };
        let v = V_FX + self.next_voice;
        self.next_voice = (self.next_voice + 1) % FX_VOICES;
        s.play(v, false, 0);
        sound::set(v, *vol, 0.0, pitch);
    }

    /// Bits picked up in quick succession climb in pitch.
    pub fn bit(&mut self) {
        if self.bit_timer > 0.0 {
            self.bit_pitch = (self.bit_pitch * 1.059).min(2.0);
        } else {
            self.bit_pitch = 1.0;
        }
        self.bit_timer = 0.6;
        self.play_pitched(Fx::Bit, self.bit_pitch);
    }

    /// The hover jets' hiss (0 = off).
    pub fn hover(&mut self, level: f32) {
        if level > 0.0 && !self.hover_on {
            self.hover.play(V_HOVER, true, 0);
            self.hover_on = true;
        }
        if self.hover_on {
            sound::set(V_HOVER, level * 0.35, 0.0, 1.0);
            if level <= 0.0 {
                sound::stop(V_HOVER);
                self.hover_on = false;
            }
        }
    }

    /// The laser sled's buzz by distance (0 = silent).
    pub fn laser(&mut self, level: f32) {
        if level > 0.01 && !self.laser_on {
            self.laser.play(V_LASER, true, 0);
            self.laser_on = true;
        }
        if self.laser_on {
            sound::set(V_LASER, level * 0.4, 0.0, 1.0);
            if level <= 0.01 {
                sound::stop(V_LASER);
                self.laser_on = false;
            }
        }
    }

    /// Switches to a song (a path on the disc); the old one fades first.
    pub fn song(&mut self, path: &'static str) {
        if self.music.current == path && self.music.next.is_none() {
            self.music.target = 0.8;
            return;
        }
        self.music.next = Some(path);
        self.music.target = 0.0;
    }

    pub fn music_volume(&mut self, v: f32) {
        if self.music.next.is_none() {
            self.music.target = v;
        }
    }

    /// The music's position in beats (for things that move on the beat).
    pub fn beats(&self, bars: f32) -> f32 {
        let m = &self.music;
        if !m.playing || m.chunks == 0 {
            return 0.0;
        }
        let pos = sound::position(V_MUSIC).unwrap_or(0);
        let h = (pos / CHUNK_SAMPLES).min(1) as usize;
        let chunk = m.held[h].min(m.chunks - 1) as u64;
        let sample = chunk * CHUNK_SAMPLES as u64 + (pos % CHUNK_SAMPLES) as u64;
        let total = m.chunks as u64 * CHUNK_SAMPLES as u64;
        let beats_per_loop = bars * 4.0;
        (sample as f64 / total as f64 * beats_per_loop as f64) as f32
    }

    pub fn update(&mut self, dt: f32) {
        self.bit_timer = (self.bit_timer - dt).max(0.0);
        let m = &mut self.music;
        // fading towards the target; a pending song starts once silent
        m.volume += (m.target - m.volume) * (dt * 3.0).min(1.0);
        if m.next.is_some() && (m.volume < 0.02 || !m.playing) && m.loading.is_none() {
            let path = m.next.take().unwrap_or("");
            sound::stop(V_MUSIC);
            m.playing = false;
            m.held = [u32::MAX; 2];
            m.current = path;
            m.file = disc::open(path);
            m.chunks = m.file.map(|f| f.size / CHUNK_BYTES as u32).unwrap_or(0);
            m.base = 0;
            m.last_pos = 0;
            m.target = 0.8;
            m.volume = 0.0;
        }
        let Some(file) = m.file else { return };
        if m.chunks < 2 {
            return;
        }
        if let Some((half, chunk)) = m.loading {
            match disc::status(MUSIC_CHANNEL) {
                Status::Busy => {}
                Status::Done(_) => {
                    m.held[half] = chunk;
                    m.loading = None;
                }
                _ => m.loading = None,
            }
        }
        let (playing_half, playing_chunk) = if m.playing {
            let pos = sound::position(V_MUSIC).unwrap_or(0);
            let h = (pos / CHUNK_SAMPLES).min(1) as usize;
            (h, m.held[h])
        } else {
            (0, 0)
        };
        let want = [
            if playing_half == 0 { playing_chunk } else { (playing_chunk + 1) % m.chunks },
            if playing_half == 1 { playing_chunk } else { (playing_chunk + 1) % m.chunks },
        ];
        if m.loading.is_none() {
            let order = if m.playing { [1 - playing_half, 1 - playing_half] } else { [0, 1] };
            for h in order {
                if m.held[h] != want[h] {
                    let dest = unsafe { m.ring.as_ptr().add(h * CHUNK_BYTES) };
                    if disc::read(MUSIC_CHANNEL, file, want[h] * CHUNK_BYTES as u32, CHUNK_BYTES as u32, dest, false) {
                        m.loading = Some((h, want[h]));
                    }
                    break;
                }
            }
        }
        if !m.playing && m.held == [0, 1] {
            // SAFETY: the ring lives as long as Audio, which outlives the voice
            unsafe { sound::play_raw(V_MUSIC, m.ring.as_ptr(), (CHUNK_BYTES * 2) as u32, tandem::lumen::snd::ADPCM, RATE, true) };
            m.playing = true;
        }
        if m.playing {
            sound::set(V_MUSIC, m.volume, 0.0, 1.0);
        }
    }
}
