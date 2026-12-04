//! Sound: the music streams from the disc through the Conduit into a ring
//! of two ADPCM chunks that one Chorus voice loops over; the engines are a
//! pitched loop per craft placed by distance and side; effects are
//! one-shot PCM voices.

use tandem::disc::{self, DmaBuf, Status};
use tandem::sound::{self, Sample};

/// Must match the asset builder.
const RATE: u32 = 22_050;
const CHUNK_SAMPLES: u32 = 1024 * 64;
const CHUNK_BYTES: usize = 1024 * tandem::lumen::snd::ADPCM_BLOCK_BYTES;
const MUSIC_CHANNEL: u32 = 2;

pub const V_MUSIC: u32 = 0;
const V_ENGINE: u32 = 1; // 1-6: one per craft
const V_BOOST: u32 = 8;
const V_SCRAPE: u32 = 9;
const V_UI: u32 = 10;
const V_UI2: u32 = 11;

pub struct Music {
    file: Option<disc::File>,
    ring: DmaBuf,
    chunks: u32,
    /// The chunk each half of the ring holds.
    held: [u32; 2],
    /// A read in flight: (half, chunk).
    loading: Option<(usize, u32)>,
    playing: bool,
    pub volume: f32,
    volume_now: f32,
}

pub struct Sfx {
    engine: Sample,
    boost: Sample,
    scrape: Sample,
    beep: Sample,
    go: Sample,
    chime: Sample,
    blip: Sample,
}

pub enum Cue {
    Beep,
    Go,
    Chime,
    Blip,
    Boost,
}

pub struct Audio {
    pub music: Music,
    sfx: Sfx,
    engines_on: bool,
    scrape_on: bool,
}

/// One craft's engine as heard from the camera.
pub struct EngineVoice {
    pub volume: f32,
    pub pan: f32,
    pub pitch: f32,
}

fn pcm(bytes: Vec<u8>) -> Sample {
    Sample { data: bytes, format: tandem::lumen::snd::PCM16, rate: RATE }
}

impl Audio {
    /// `load` reads a whole (LZ) file during the loading screen.
    pub fn new(mut load: impl FnMut(&str) -> Vec<u8>) -> Audio {
        let sfx = Sfx {
            engine: pcm(load("SND/ENGINE.LZ")),
            boost: pcm(load("SND/BOOST.LZ")),
            scrape: pcm(load("SND/SCRAPE.LZ")),
            beep: pcm(load("SND/BEEP.LZ")),
            go: pcm(load("SND/GO.LZ")),
            chime: pcm(load("SND/CHIME.LZ")),
            blip: pcm(load("SND/BLIP.LZ")),
        };
        let file = disc::open("SND/HARBOUR.ADP");
        let chunks = file.map(|f| f.size / CHUNK_BYTES as u32).unwrap_or(0);
        let music = Music {
            file,
            ring: DmaBuf::new(CHUNK_BYTES * 2),
            chunks,
            held: [u32::MAX; 2],
            loading: None,
            playing: false,
            volume: 0.0,
            volume_now: 0.0,
        };
        Audio { music, sfx, engines_on: false, scrape_on: false }
    }

    pub fn cue(&self, c: Cue) {
        let (s, v, vol) = match c {
            Cue::Beep => (&self.sfx.beep, V_UI, 0.7),
            Cue::Go => (&self.sfx.go, V_UI, 0.8),
            Cue::Chime => (&self.sfx.chime, V_UI2, 0.7),
            Cue::Blip => (&self.sfx.blip, V_UI2, 0.5),
            Cue::Boost => (&self.sfx.boost, V_BOOST, 0.75),
        };
        s.play(v, false, 0);
        sound::set(v, vol, 0.0, 1.0);
    }

    /// Engine voices for each craft (None silences one); `scrape` is the
    /// player's barrier contact (0..1).
    pub fn engines(&mut self, voices: &[Option<EngineVoice>], scrape: f32) {
        if !self.engines_on {
            for i in 0..voices.len() as u32 {
                self.sfx.engine.play(V_ENGINE + i, true, 0);
                sound::set(V_ENGINE + i, 0.0, 0.0, 1.0);
            }
            self.sfx.scrape.play(V_SCRAPE, true, 0);
            sound::set(V_SCRAPE, 0.0, 0.0, 1.0);
            self.engines_on = true;
            self.scrape_on = true;
        }
        for (i, v) in voices.iter().enumerate() {
            match v {
                Some(e) => sound::set(V_ENGINE + i as u32, e.volume, e.pan, e.pitch),
                None => sound::set(V_ENGINE + i as u32, 0.0, 0.0, 1.0),
            }
        }
        if self.scrape_on {
            sound::set(V_SCRAPE, scrape * 0.6, 0.0, 0.9 + scrape * 0.2);
        }
    }

    pub fn silence_engines(&mut self) {
        if self.engines_on {
            for i in 0..6 {
                sound::stop(V_ENGINE + i);
            }
            sound::stop(V_SCRAPE);
            self.engines_on = false;
            self.scrape_on = false;
        }
    }

    /// Keeps the music ring fed. Call once a frame.
    pub fn update(&mut self, dt: f32) {
        let m = &mut self.music;
        let Some(file) = m.file else { return };
        if m.chunks < 2 {
            return;
        }
        // a finished read
        if let Some((half, chunk)) = m.loading {
            match disc::status(MUSIC_CHANNEL) {
                Status::Busy => {}
                Status::Done(_) => {
                    m.held[half] = chunk;
                    m.loading = None;
                }
                _ => {
                    m.loading = None;
                }
            }
        }
        // which half is playing, and what should be in the other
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
            // the playing half first (only before the music starts), then the other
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
            // play straight from the ring
            // SAFETY: the ring lives as long as Audio, which outlives the voice
            unsafe { sound::play_raw(V_MUSIC, m.ring.as_ptr(), (CHUNK_BYTES * 2) as u32, tandem::lumen::snd::ADPCM, RATE, true) };
            m.playing = true;
        }
        m.volume_now += (m.volume - m.volume_now) * (dt * 1.5).min(1.0);
        if m.playing {
            sound::set(V_MUSIC, m.volume_now, 0.0, 1.0);
        }
    }
}
