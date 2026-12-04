//! The Intella Tandem game SDK for Rust.
//!
//! Build games for `wasm32-unknown-unknown` as a `cdylib` and start them with
//! [`main!`]:
//!
//! ```ignore
//! tandem::main!(run);
//! fn run() {
//!     loop {
//!         // update, draw, then wait for the next frame
//!         tandem::vsync();
//!     }
//! }
//! ```
//!
//! Everything here is a thin layer over the console's calls in [`sys`]. See
//! the developer guide (`docs/sdk/`) for the hardware and its quirks.

pub use lumen;
pub use lumen::{cmd, hw, pad as buttons, shader, snd as sound_format, tex};

pub mod disc;
pub mod gpu;
pub mod lcd;
pub mod math;
pub mod save;
pub mod sound;

/// The console's raw calls.
pub mod sys {
    #[link(wasm_import_module = "tandem")]
    extern "C" {
        pub fn sys_log(ptr: *const u8, len: usize);
        pub fn sys_frame() -> i64;
        pub fn sys_cycles() -> i64;
        pub fn sys_time() -> i64;
        pub fn sys_bay_b() -> i32;
        pub fn sys_exit() -> !;
        pub fn vsync();

        pub fn pad_buttons(port: u32) -> i32;
        pub fn pad_axis(port: u32, axis: u32) -> i32;

        pub fn gpu_init(addr: *const u32, bytes: u32) -> i32;
        pub fn gpu_put(offset: u32);
        pub fn gpu_get() -> u32;
        pub fn gpu_fence() -> u32;

        pub fn snd_play(voice: u32, addr: *const u8, len: u32, format: u32, rate: u32, flags: u32, loop_start: u32) -> i32;
        pub fn snd_set(voice: u32, volume: f32, pan: f32, pitch: f32);
        pub fn snd_stop(voice: u32);
        pub fn snd_pos(voice: u32) -> i32;

        pub fn disc_open(path: *const u8, len: usize) -> i32;
        pub fn disc_size(file: i32) -> i32;
        pub fn conduit_read(channel: u32, file: i32, offset: u32, dest: *mut u8, len: u32, flags: u32) -> i32;
        pub fn conduit_status(channel: u32) -> i32;
        pub fn conduit_result(channel: u32) -> i32;

        pub fn save_write(name: *const u8, name_len: usize, data: *const u8, len: usize) -> i32;
        pub fn save_read(name: *const u8, name_len: usize, data: *mut u8, cap: usize) -> i32;
        pub fn lcd_present(frame: *const u8) -> i32;
        pub fn sys_source() -> i32;

        pub fn bay_state() -> i32;
        pub fn bay_changes() -> i32;
        pub fn cd_tracks() -> i32;
        pub fn cd_track_length(track: u32) -> f32;
        pub fn cd_play(track: u32) -> i32;
        pub fn cd_stop();
        pub fn cd_volume(volume: f32);
        pub fn cd_track() -> i32;
        pub fn cd_time() -> f32;
    }
}

/// Defines the game's entry point and routes panics to the console log.
#[macro_export]
macro_rules! main {
    ($f:path) => {
        #[no_mangle]
        pub extern "C" fn tandem_main() {
            ::std::panic::set_hook(::std::boxed::Box::new(|info| {
                $crate::log(&::std::format!("panic: {}", info));
            }));
            $f()
        }
    };
}

/// Writes a line to the console log (shown in Creator Mode).
pub fn log(s: &str) {
    unsafe { sys::sys_log(s.as_ptr(), s.len()) }
}

/// Waits for the next vertical blank (60 Hz).
pub fn vsync() {
    unsafe { sys::vsync() }
}

/// Frames since the game started.
pub fn frame() -> u64 {
    unsafe { sys::sys_frame() as u64 }
}

/// CPU cycles used so far this frame (16,666,666 per frame).
pub fn cycles() -> u64 {
    unsafe { sys::sys_cycles() as u64 }
}

/// The console clock, in Unix seconds.
pub fn time() -> i64 {
    unsafe { sys::sys_time() }
}

/// Which module is in Bay B (see [`lumen::bay_b`]).
pub fn bay_b() -> i32 {
    unsafe { sys::sys_bay_b() }
}

/// Where the game is running from: [`lumen::source::DISC`], `HDD` or `CACHE`.
/// Installed games can stream more aggressively.
pub fn source() -> i32 {
    unsafe { sys::sys_source() }
}

/// Quits to the home screen.
pub fn exit() -> ! {
    unsafe { sys::sys_exit() }
}

/// Controller state for port 0.
#[derive(Clone, Copy, Default, Debug)]
pub struct Pad {
    pub buttons: u32,
    /// Sticks, -1..1 (y is down-positive).
    pub lx: f32,
    pub ly: f32,
    pub rx: f32,
    pub ry: f32,
    /// Analogue triggers, 0..1.
    pub lt: f32,
    pub rt: f32,
}

impl Pad {
    pub fn read() -> Pad {
        unsafe {
            let axis = |a| sys::pad_axis(0, a) as f32;
            Pad {
                buttons: sys::pad_buttons(0) as u32,
                lx: axis(lumen::pad::LX) / 127.0,
                ly: axis(lumen::pad::LY) / 127.0,
                rx: axis(lumen::pad::RX) / 127.0,
                ry: axis(lumen::pad::RY) / 127.0,
                lt: axis(lumen::pad::LT) / 255.0,
                rt: axis(lumen::pad::RT) / 255.0,
            }
        }
    }

    pub fn held(&self, b: u32) -> bool {
        self.buttons & b != 0
    }

    /// Buttons down now but not in `prev`.
    pub fn pressed(&self, prev: &Pad, b: u32) -> bool {
        self.held(b) && !prev.held(b)
    }
}
