//! Sound: each area's music is an ADPCM song held whole in RAM and looped by
//! one Chorus voice; effects are PCM, loaded at boot. A music CD in Bay A
//! plays through the Chorus's CD input instead (see `game`).

use tandem::disc::DmaBuf;
use tandem::sound::{self, Sample};

const RATE: u32 = 22_050;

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

/// The music: whole songs held in RAM (loaded at the loading points, from
/// the disc or the flash copy), so the disc can leave the drive while you
/// play. One voice loops the current song; switching fades out first.
struct Music {
    songs: Vec<(&'static str, DmaBuf)>,
    /// The song asked for, waiting for the old one to fade out.
    next: Option<&'static str>,
    current: &'static str,
    samples: u32,
    playing: bool,
    volume: f32,
    target: f32,
    /// Ducked to silence while a music CD plays (the song keeps running so
    /// things still move on its beat).
    duck: f32,
    duck_target: f32,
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
            music: Music { songs: Vec::new(), next: None, current: "", samples: 0, playing: false, volume: 0.0, target: 0.0, duck: 1.0, duck_target: 1.0 },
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

    /// Whether a song is in RAM.
    pub fn has(&self, path: &str) -> bool {
        self.music.songs.iter().any(|s| s.0 == path)
    }

    /// The bytes of a song in RAM (to copy it to flash).
    pub fn song_bytes(&self, path: &str) -> Option<&[u8]> {
        self.music.songs.iter().find(|s| s.0 == path).map(|s| s.1.bytes())
    }

    /// Keeps a song in RAM (from the disc or flash).
    pub fn insert(&mut self, path: &'static str, bytes: &[u8]) {
        if self.has(path) {
            return;
        }
        let mut b = DmaBuf::new(bytes.len());
        // SAFETY: the buffer holds bytes.len() bytes
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), b.as_ptr(), bytes.len()) };
        self.music.songs.push((path, b));
    }

    /// RAM used by songs.
    pub fn song_ram(&self) -> usize {
        self.music.songs.iter().map(|s| s.1.len()).sum()
    }

    /// Switches to a song in RAM; the old one fades first.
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

    /// Silences the game's music (for a music CD) or brings it back.
    pub fn duck(&mut self, on: bool) {
        self.music.duck_target = if on { 0.0 } else { 1.0 };
    }

    /// The music's position in beats (for things that move on the beat).
    pub fn beats(&self, bars: f32) -> f32 {
        let m = &self.music;
        if !m.playing || m.samples == 0 {
            return 0.0;
        }
        let pos = sound::position(V_MUSIC).unwrap_or(0) as f64;
        (pos / m.samples as f64 * bars as f64 * 4.0) as f32
    }

    pub fn update(&mut self, dt: f32) {
        self.bit_timer = (self.bit_timer - dt).max(0.0);
        let m = &mut self.music;
        m.volume += (m.target - m.volume) * (dt * 3.0).min(1.0);
        m.duck += (m.duck_target - m.duck) * (dt * 2.5).min(1.0);
        if m.next.is_some() && (m.volume < 0.02 || !m.playing) {
            let path = m.next.unwrap();
            if let Some((_, buf)) = m.songs.iter_mut().find(|s| s.0 == path) {
                m.next = None;
                sound::stop(V_MUSIC);
                m.current = path;
                m.samples = (buf.len() / tandem::lumen::snd::ADPCM_BLOCK_BYTES * tandem::lumen::snd::ADPCM_BLOCK_SAMPLES) as u32;
                // SAFETY: songs are never dropped while Audio lives
                unsafe { sound::play_raw(V_MUSIC, buf.as_ptr(), buf.len() as u32, tandem::lumen::snd::ADPCM, RATE, true) };
                m.playing = true;
                m.target = 0.8;
                m.volume = 0.0;
            }
        }
        if m.playing {
            sound::set(V_MUSIC, m.volume * m.duck, 0.0, 1.0);
        }
    }
}
