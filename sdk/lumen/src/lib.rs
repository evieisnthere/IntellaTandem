//! Intella Tandem hardware definitions shared by the console and the SDK.
//!
//! - [`cmd`]: the Lumen GPU's command FIFO format.
//! - [`shader`]: vertex and pixel program bytecode, and [`shader::assemble`].
//! - [`tex`]: texture formats and the GPU's swizzled (tiled) layout.
//! - [`lz`]: the Conduit's hardware LZ format (LZ4 block format).
//!
//! The crate has no dependencies and works on the console, the host and in
//! games (wasm32).

#![no_std]
extern crate alloc;

pub mod cmd;
pub mod lz;
pub mod shader;
pub mod tex;

/// Hardware constants.
pub mod hw {
    /// CPU clock: Intella C7, 1.0 GHz.
    pub const CPU_HZ: u64 = 1_000_000_000;
    /// CPU cycles in one 60 Hz frame.
    pub const FRAME_CYCLES: u64 = CPU_HZ / 60;
    /// CPU cycles charged per WebAssembly instruction (on average).
    pub const CYCLES_PER_OP: u64 = 2;
    /// GPU clock: Lumen, 250 MHz. One GPU cycle is four CPU cycles.
    pub const GPU_HZ: u64 = 250_000_000;
    /// Pixel pipelines.
    pub const PIXEL_PIPES: u64 = 4;
    /// Vertex shader units.
    pub const VERTEX_UNITS: u64 = 2;
    /// Total RAM.
    pub const RAM: usize = 64 << 20;
    /// RAM the system keeps for display and depth buffers.
    pub const SYSTEM_RESERVED: usize = 4 << 20;
    /// RAM a game can use (its WebAssembly memory limit).
    pub const GAME_RAM: usize = RAM - SYSTEM_RESERVED;
    /// Display size.
    pub const WIDTH: u32 = 640;
    pub const HEIGHT: u32 = 480;
    /// Largest command FIFO ring.
    pub const FIFO_MAX: u32 = 512 << 10;
    /// DMA alignment: Conduit targets round down to this.
    pub const DMA_ALIGN: u32 = 32;
    /// Chorus hardware voices.
    pub const VOICES: u32 = 64;
    /// Chorus mixing rate.
    pub const AUDIO_HZ: u32 = 48_000;
    /// Internal flash for saves.
    pub const FLASH: u64 = 16 << 20;
    /// Disc sector size.
    pub const SECTOR: u32 = 2048;
}

/// Controller buttons, as bits of the value `pad_buttons` returns.
pub mod pad {
    pub const UP: u32 = 1 << 0;
    pub const DOWN: u32 = 1 << 1;
    pub const LEFT: u32 = 1 << 2;
    pub const RIGHT: u32 = 1 << 3;
    /// Face keys I (teal), II (amber), III (coral), IV (violet).
    pub const I: u32 = 1 << 4;
    pub const II: u32 = 1 << 5;
    pub const III: u32 = 1 << 6;
    pub const IV: u32 = 1 << 7;
    pub const L1: u32 = 1 << 8;
    pub const R1: u32 = 1 << 9;
    pub const L2: u32 = 1 << 10;
    pub const R2: u32 = 1 << 11;
    pub const START: u32 = 1 << 12;
    pub const SELECT: u32 = 1 << 13;
    pub const L3: u32 = 1 << 14;
    pub const R3: u32 = 1 << 15;

    /// Axes for `pad_axis`: sticks are -127..=127, triggers 0..=255.
    pub const LX: u32 = 0;
    pub const LY: u32 = 1;
    pub const RX: u32 = 2;
    pub const RY: u32 = 3;
    pub const LT: u32 = 4;
    pub const RT: u32 = 5;
}

/// Bay B modules, as `sys_bay_b` returns them.
pub mod bay_b {
    pub const EMPTY: i32 = 0;
    pub const DVD: i32 = 1;
    pub const HDD: i32 = 2;
    pub const NETWORK: i32 = 3;
    pub const OVERDRIVE: i32 = 4;
}

/// Where the game is running from, as `sys_source` returns it. Installed
/// games read ~3-8x faster than discs and seek ~10x quicker.
pub mod source {
    pub const DISC: i32 = 0;
    pub const HDD: i32 = 1;
    /// The Network module's 2 GB cache drive.
    pub const CACHE: i32 = 2;
}

/// What is in Bay A, as `bay_state` returns it. A game keeps running when
/// its disc is taken out: reads fail until it comes back, so games that keep
/// what they need in RAM (or in flash) can let the player swap in a music CD
/// and play its tracks through the Chorus's CD input.
pub mod bay {
    /// No disc, tray closed.
    pub const EMPTY: i32 = 0;
    pub const OPEN: i32 = 1;
    /// A disc is spinning up.
    pub const READING: i32 = 2;
    /// The disc the game was started from (or another copy of it).
    pub const GAME: i32 = 3;
    /// An audio CD: its tracks can be played with `cd_play`.
    pub const AUDIO: i32 = 4;
    /// Any other disc.
    pub const OTHER: i32 = 5;
}

/// Chorus sample formats and flags.
pub mod snd {
    /// Signed 16-bit little-endian, mono.
    pub const PCM16: u32 = 0;
    /// Signed 8-bit, mono.
    pub const PCM8: u32 = 1;
    /// IMA ADPCM in 36-byte blocks of 64 samples (see the developer guide).
    pub const ADPCM: u32 = 2;
    /// Loop from `loop_start` (in samples) to the end.
    pub const LOOP: u32 = 1;
    /// ADPCM block: 4-byte header (i16 predictor, u8 step index, u8 0) + 32 bytes.
    pub const ADPCM_BLOCK_BYTES: usize = 36;
    pub const ADPCM_BLOCK_SAMPLES: usize = 64;
}

/// Conduit DMA channel status, as `conduit_status` returns it.
pub mod conduit {
    pub const IDLE: i32 = 0;
    pub const BUSY: i32 = 1;
    pub const DONE: i32 = 2;
    pub const ERROR: i32 = -1;
    /// `conduit_read` flag: the data is LZ-compressed on disc.
    pub const LZ: u32 = 1;
    pub const CHANNELS: u32 = 4;
}

/// The controller's LCD: 96 x 64 pixels, four shades, refreshed at 30 Hz.
///
/// A frame is 2 bits per pixel, rows top to bottom, four pixels per byte
/// with the leftmost in the top two bits. Shade 0 is the bare panel, 3 the
/// darkest segment. `lcd_present` copies a frame to the pad; it shows at
/// the pad's next refresh (the newest frame wins).
pub mod lcd {
    pub const WIDTH: u32 = 96;
    pub const HEIGHT: u32 = 64;
    pub const BYTES: usize = (WIDTH * HEIGHT / 4) as usize;
    pub const HZ: u32 = 30;
    /// CPU cycles `lcd_present` costs (packing the USB transfer).
    pub const PRESENT_CYCLES: u64 = 40_000;
}

/// IMA ADPCM in the Chorus block format.
pub mod adpcm {
    use alloc::vec::Vec;

    pub const STEPS: [i32; 89] = [
        7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66, 73, 80, 88, 97, 107, 118, 130,
        143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449, 494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282,
        1411, 1552, 1707, 1878, 2066, 2272, 2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630,
        9493, 10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767,
    ];
    pub const INDEX: [i32; 16] = [-1, -1, -1, -1, 2, 4, 6, 8, -1, -1, -1, -1, 2, 4, 6, 8];

    fn step(pred: &mut i32, idx: &mut i32, n: i32) {
        let s = STEPS[*idx as usize];
        let mut diff = s >> 3;
        if n & 4 != 0 {
            diff += s;
        }
        if n & 2 != 0 {
            diff += s >> 1;
        }
        if n & 1 != 0 {
            diff += s >> 2;
        }
        *pred = if n & 8 != 0 { *pred - diff } else { *pred + diff }.clamp(-32768, 32767);
        *idx = (*idx + INDEX[n as usize]).clamp(0, 88);
    }

    /// Encodes 16-bit mono samples into 36-byte blocks of 64 samples (the
    /// last block is padded with silence).
    pub fn encode(samples: &[i16]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut pred = 0i32;
        let mut idx = 0i32;
        for block in samples.chunks(crate::snd::ADPCM_BLOCK_SAMPLES) {
            out.extend_from_slice(&(pred as i16).to_le_bytes());
            out.push(idx as u8);
            out.push(0);
            let mut nibbles = [0u8; 64];
            for (i, nb) in nibbles.iter_mut().enumerate() {
                let target = *block.get(i).unwrap_or(&0) as i32;
                // choose the nibble whose decoded value lands closest
                let mut best = (i32::MAX, 0, pred, idx);
                for n in 0..16 {
                    let (mut p, mut x) = (pred, idx);
                    step(&mut p, &mut x, n);
                    let e = (p - target).abs();
                    if e < best.0 {
                        best = (e, n, p, x);
                    }
                }
                *nb = best.1 as u8;
                pred = best.2;
                idx = best.3;
            }
            for k in 0..32 {
                out.push(nibbles[2 * k] | nibbles[2 * k + 1] << 4);
            }
        }
        out
    }

    /// Decodes blocks (for tools and tests).
    pub fn decode(data: &[u8]) -> Vec<i16> {
        let mut out = Vec::new();
        for b in data.chunks_exact(crate::snd::ADPCM_BLOCK_BYTES) {
            let mut pred = i16::from_le_bytes([b[0], b[1]]) as i32;
            let mut idx = (b[2] as i32).clamp(0, 88);
            for i in 0..64 {
                let byte = b[4 + i / 2];
                let n = if i % 2 == 0 { byte & 15 } else { byte >> 4 } as i32;
                step(&mut pred, &mut idx, n);
                out.push(pred as i16);
            }
        }
        out
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn round_trip() {
            let s: alloc::vec::Vec<i16> = (0..6400).map(|i| ((i as f32 * 0.05).sin() * 12000.0) as i16).collect();
            let d = super::decode(&super::encode(&s));
            let err: f32 = s.iter().zip(&d).map(|(a, b)| (*a as f32 - *b as f32).abs()).sum::<f32>() / s.len() as f32;
            assert!(err < 300.0, "error {}", err);
        }
    }
}
