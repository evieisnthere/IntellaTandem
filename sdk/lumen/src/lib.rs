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
