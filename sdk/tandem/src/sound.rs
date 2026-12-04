//! Chorus: 64 mono voices playing samples straight from RAM.

use lumen::snd;

/// Sample data in RAM. Keep it alive while a voice plays it.
pub struct Sample {
    pub data: Vec<u8>,
    pub format: u32,
    pub rate: u32,
}

impl Sample {
    pub fn pcm16(samples: &[i16], rate: u32) -> Sample {
        Sample { data: samples.iter().flat_map(|s| s.to_le_bytes()).collect(), format: snd::PCM16, rate }
    }

    /// IMA ADPCM made with `tandem-sdk adpcm` (36-byte blocks).
    pub fn adpcm(data: Vec<u8>, rate: u32) -> Sample {
        Sample { data, format: snd::ADPCM, rate }
    }

    /// Starts `voice` (0-63) on this sample. `looping` loops from `loop_start`
    /// (in samples) to the end.
    pub fn play(&self, voice: u32, looping: bool, loop_start: u32) -> bool {
        let flags = if looping { snd::LOOP } else { 0 };
        unsafe { crate::sys::snd_play(voice, self.data.as_ptr(), self.data.len() as u32, self.format, self.rate, flags, loop_start) != 0 }
    }
}

/// Volume (0..4, 1 = full), pan (-1 left .. 1 right) and pitch (1 = normal).
pub fn set(voice: u32, volume: f32, pan: f32, pitch: f32) {
    unsafe { crate::sys::snd_set(voice, volume, pan, pitch) }
}

pub fn stop(voice: u32) {
    unsafe { crate::sys::snd_stop(voice) }
}

/// Play position in samples, or None when the voice is stopped.
pub fn position(voice: u32) -> Option<u32> {
    let p = unsafe { crate::sys::snd_pos(voice) };
    (p >= 0).then_some(p as u32)
}

/// Starts `voice` on sample data you manage yourself, such as a streaming
/// ring the Conduit refills while it plays.
///
/// # Safety
/// `data..data+len` must stay valid while the voice plays.
pub unsafe fn play_raw(voice: u32, data: *const u8, len: u32, format: u32, rate: u32, looping: bool) -> bool {
    let flags = if looping { snd::LOOP } else { 0 };
    unsafe { crate::sys::snd_play(voice, data, len, format, rate, flags, 0) != 0 }
}
