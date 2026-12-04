//! Chorus, the Tandem's audio DSP: 64 mono hardware voices mixed at 48 kHz.
//!
//! Voices play sample data straight out of main RAM (PCM16, PCM8 or IMA
//! ADPCM), so a game can stream music by refilling a looping buffer. The
//! mixer runs once per frame and reads RAM as it is at that moment.

use lumen::{hw, snd};

use crate::audio::{new_stream, Stream};

#[derive(Clone, Copy)]
pub struct Voice {
    addr: u32,
    /// length in samples
    len: u32,
    format: u32,
    rate: f32,
    looping: bool,
    loop_start: u32,
    pos: f64,
    pub playing: bool,
    vol: f32,
    pan: f32,
    pitch: f32,
    /// decoded ADPCM block cache
    block: u32,
    cache: [i16; snd::ADPCM_BLOCK_SAMPLES],
    cached: bool,
}

pub struct Chorus {
    pub voices: [Voice; hw::VOICES as usize],
    pub stream: Stream,
    pub master: f32,
    /// The CD input: an audio CD's tracks at 44.1 kHz, resampled and mixed
    /// in after the voices.
    pub cd: Option<Stream>,
    pub cd_volume: f32,
    cd_gain: f32,
    cd_frac: f64,
}

const STEPS: [i32; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66, 73, 80, 88, 97, 107, 118, 130, 143,
    157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449, 494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411,
    1552, 1707, 1878, 2066, 2272, 2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630, 9493,
    10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767,
];
const INDEX: [i32; 16] = [-1, -1, -1, -1, 2, 4, 6, 8, -1, -1, -1, -1, 2, 4, 6, 8];

/// Decodes one 36-byte IMA ADPCM block into 64 samples.
pub fn adpcm_block(b: &[u8], out: &mut [i16; snd::ADPCM_BLOCK_SAMPLES]) {
    let mut pred = i16::from_le_bytes([b[0], b[1]]) as i32;
    let mut idx = (b[2] as i32).clamp(0, 88);
    for i in 0..snd::ADPCM_BLOCK_SAMPLES {
        let byte = b[4 + i / 2];
        let n = if i % 2 == 0 { byte & 15 } else { byte >> 4 } as i32;
        let step = STEPS[idx as usize];
        let mut diff = step >> 3;
        if n & 4 != 0 {
            diff += step;
        }
        if n & 2 != 0 {
            diff += step >> 1;
        }
        if n & 1 != 0 {
            diff += step >> 2;
        }
        pred = if n & 8 != 0 { pred - diff } else { pred + diff }.clamp(-32768, 32767);
        idx = (idx + INDEX[n as usize]).clamp(0, 88);
        out[i] = pred as i16;
    }
}

impl Default for Voice {
    fn default() -> Voice {
        Voice {
            addr: 0,
            len: 0,
            format: 0,
            rate: 0.0,
            looping: false,
            loop_start: 0,
            pos: 0.0,
            playing: false,
            vol: 1.0,
            pan: 0.0,
            pitch: 1.0,
            block: 0,
            cache: [0; snd::ADPCM_BLOCK_SAMPLES],
            cached: false,
        }
    }
}

impl Voice {
    fn sample(&mut self, mem: &[u8], i: u32) -> f32 {
        match self.format {
            snd::PCM16 => {
                let a = self.addr as usize + i as usize * 2;
                mem.get(a..a + 2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0).unwrap_or(0.0)
            }
            snd::PCM8 => mem.get(self.addr as usize + i as usize).map(|&b| b as i8 as f32 / 128.0).unwrap_or(0.0),
            snd::ADPCM => {
                let blk = i / snd::ADPCM_BLOCK_SAMPLES as u32;
                if !self.cached || self.block != blk {
                    let a = self.addr as usize + blk as usize * snd::ADPCM_BLOCK_BYTES;
                    match mem.get(a..a + snd::ADPCM_BLOCK_BYTES) {
                        Some(b) => adpcm_block(b, &mut self.cache),
                        None => self.cache = [0; snd::ADPCM_BLOCK_SAMPLES],
                    }
                    self.block = blk;
                    self.cached = true;
                }
                self.cache[i as usize % snd::ADPCM_BLOCK_SAMPLES] as f32 / 32768.0
            }
            _ => 0.0,
        }
    }
}

impl Chorus {
    pub fn new() -> Chorus {
        let stream = new_stream(hw::AUDIO_HZ as f32);
        stream.lock().unwrap().gain = 1.0;
        Chorus { voices: [Voice { vol: 1.0, pitch: 1.0, ..Voice::default() }; hw::VOICES as usize], stream, master: 1.0, cd: None, cd_volume: 1.0, cd_gain: 0.0, cd_frac: 0.0 }
    }

    /// `len` is in bytes, as the game sees its buffer.
    pub fn play(&mut self, v: u32, addr: u32, len: u32, format: u32, rate: u32, flags: u32, loop_start: u32) -> bool {
        let Some(voice) = self.voices.get_mut(v as usize) else { return false };
        let samples = match format {
            snd::PCM16 => len / 2,
            snd::PCM8 => len,
            snd::ADPCM => len / snd::ADPCM_BLOCK_BYTES as u32 * snd::ADPCM_BLOCK_SAMPLES as u32,
            _ => return false,
        };
        *voice = Voice {
            addr,
            len: samples,
            format,
            rate: (rate as f32).clamp(1000.0, 96_000.0),
            looping: flags & snd::LOOP != 0,
            loop_start: loop_start.min(samples.saturating_sub(1)),
            pos: 0.0,
            playing: samples > 0,
            vol: voice.vol,
            pan: voice.pan,
            pitch: voice.pitch,
            ..Voice::default()
        };
        true
    }

    pub fn set(&mut self, v: u32, vol: f32, pan: f32, pitch: f32) {
        if let Some(voice) = self.voices.get_mut(v as usize) {
            voice.vol = vol.clamp(0.0, 4.0);
            voice.pan = pan.clamp(-1.0, 1.0);
            voice.pitch = pitch.clamp(0.0, 8.0);
        }
    }

    pub fn stop(&mut self, v: u32) {
        if let Some(voice) = self.voices.get_mut(v as usize) {
            voice.playing = false;
        }
    }

    /// Current play position in samples, or -1 when stopped.
    pub fn position(&self, v: u32) -> i32 {
        match self.voices.get(v as usize) {
            Some(voice) if voice.playing => voice.pos as i32,
            _ => -1,
        }
    }

    pub fn active(&self) -> usize {
        self.voices.iter().filter(|v| v.playing).count()
    }

    /// Mixes enough audio to keep about three frames buffered.
    pub fn mix(&mut self, mem: &[u8]) {
        let have = self.stream.lock().unwrap().frames.len();
        let target = hw::AUDIO_HZ as usize / 20;
        if have >= target {
            return;
        }
        let n = target - have;
        let mut out = vec![[0.0f32; 2]; n];
        for voice in self.voices.iter_mut().filter(|v| v.playing) {
            let step = voice.rate as f64 * voice.pitch as f64 / hw::AUDIO_HZ as f64;
            // equal-power pan
            let ang = (voice.pan + 1.0) * std::f32::consts::FRAC_PI_4;
            let (gl, gr) = (ang.cos() * voice.vol, ang.sin() * voice.vol);
            for o in out.iter_mut() {
                let i = voice.pos as u32;
                let f = (voice.pos - i as f64) as f32;
                let a = voice.sample(mem, i);
                let next = if i + 1 < voice.len { i + 1 } else if voice.looping { voice.loop_start } else { i };
                let b = voice.sample(mem, next);
                let s = a + (b - a) * f;
                o[0] += s * gl;
                o[1] += s * gr;
                voice.pos += step;
                if voice.pos >= voice.len as f64 {
                    if voice.looping {
                        let span = (voice.len - voice.loop_start).max(1) as f64;
                        while voice.pos >= voice.len as f64 {
                            voice.pos -= span;
                        }
                    } else {
                        voice.playing = false;
                        break;
                    }
                }
            }
        }
        if let Some(cd) = &self.cd {
            let mut c = cd.lock().unwrap();
            let step = 44_100.0 / hw::AUDIO_HZ as f64;
            // a short ramp on volume changes
            let ramp = 1.0 / (hw::AUDIO_HZ as f32 * 0.05);
            let mut consumed = 0u64;
            for o in out.iter_mut() {
                if c.paused || c.frames.len() < 2 {
                    break;
                }
                let f = self.cd_frac as f32;
                let (a, b) = (c.frames[0], c.frames[1]);
                let g = self.cd_gain * 2.0;
                o[0] += (a[0] + (b[0] - a[0]) * f) * g;
                o[1] += (a[1] + (b[1] - a[1]) * f) * g;
                self.cd_gain += (self.cd_volume - self.cd_gain).clamp(-ramp, ramp);
                self.cd_frac += step;
                while self.cd_frac >= 1.0 {
                    self.cd_frac -= 1.0;
                    c.frames.pop_front();
                    consumed += 1;
                }
            }
            c.consumed += consumed;
        }
        let m = self.master * 0.5;
        let mut s = self.stream.lock().unwrap();
        s.frames.extend(out.into_iter().map(|[l, r]| [(l * m).tanh(), (r * m).tanh()]));
    }
}
