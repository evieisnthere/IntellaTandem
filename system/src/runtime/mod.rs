//! The game runtime: a WebAssembly sandbox with the Tandem's hardware.
//!
//! A game is a WebAssembly module that exports `memory` and `tandem_main`
//! and imports the console's functions from the `tandem` module. Its linear
//! memory is the console's RAM (60 MB; the system keeps 4 MB for the display
//! buffers). Every instruction costs CPU cycles: about 16.7 million fit in a
//! 60 Hz frame. A game runs its own loop and calls `vsync()` once per frame;
//! a game that is still running when the frame ends simply misses it, and
//! the GPU keeps showing the last finished image.

pub mod chorus;
pub mod conduit;
pub mod gpu;

use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};

use lumen::hw;
use wasmtime::{Caller, Config, Engine, Linker, Module, Store, StoreLimits, StoreLimitsBuilder};

use chorus::Chorus;
use conduit::Conduit;
use gpu::Gpu;

/// Fuel units between checks; one unit is one WebAssembly instruction.
const SLICE: u64 = 40_000;
const FUEL: u64 = u64::MAX / 4;
/// Cycles charged for a call into the console.
const CALL_CYCLES: u64 = 120;

/// The console's controller state, as the game reads it.
#[derive(Clone, Copy, Default)]
pub struct PadState {
    pub buttons: u32,
    pub axes: [i32; 6],
}

/// Per-frame performance numbers, for Creator Mode's overlay.
#[derive(Clone, Copy, Default)]
pub struct Perf {
    pub cpu: f32,
    pub gpu: f32,
    pub fifo: f32,
    pub ram: usize,
    pub dropped: u64,
    pub frames: u64,
    pub triangles: u64,
    pub pixels: u64,
    pub voices: usize,
    pub disc: bool,
}

pub struct Hw {
    pub gpu: Gpu,
    pub chorus: Chorus,
    pub conduit: Conduit,
    pub pad: PadState,
    pub frame: u64,
    /// Console time at the start of this frame, in CPU cycles since launch.
    pub frame_start: u64,
    /// Fuel used up to the last checkpoint this frame.
    pub(crate) used: u64,
    pub(crate) vsync: bool,
    pub log: Vec<String>,
    pub saves: PathBuf,
    pub game_id: String,
    pub title: String,
    pub bay_b: i32,
    pub unix_time: i64,
    pub exit: bool,
    pub(crate) ram: (usize, usize),
    /// The controller LCD as shown, and the newest frame sent to it.
    pub lcd: Vec<u8>,
    pub(crate) lcd_next: Option<Vec<u8>>,
    /// Whether the game has ever drawn to the LCD.
    pub lcd_used: bool,
    /// Bay A as the game sees it (lumen::bay) and a change counter.
    pub bay: i32,
    pub bay_changes: i32,
    /// An audio CD's player while one is in Bay A.
    pub cd: Option<crate::cdaudio::CdPlayer>,
}

impl Hw {
    /// CPU time into this frame, in cycles.
    pub fn now(&self) -> u64 {
        self.used * hw::CYCLES_PER_OP
    }

    /// The game's RAM. Only valid while the game is suspended or inside a
    /// console call (its memory never moves: see `Config::memory_may_move`).
    fn ram(&self) -> &'static mut [u8] {
        if self.ram.0 == 0 {
            return &mut [];
        }
        unsafe { std::slice::from_raw_parts_mut(self.ram.0 as *mut u8, self.ram.1) }
    }
}

struct Data {
    hw: Arc<Mutex<Hw>>,
    limits: StoreLimits,
    memory: Option<wasmtime::Memory>,
    fuel_frame: u64,
}

pub enum State {
    Running,
    Exited,
    Crashed(String),
}

type GameFuture = Pin<Box<dyn Future<Output = Result<(), String>> + Send>>;

pub struct Game {
    pub hw: Arc<Mutex<Hw>>,
    fut: Option<GameFuture>,
    pub state: State,
    pub perf: Perf,
}

/// Completes the second time it is polled.
struct YieldOnce(bool);

impl Future for YieldOnce {
    type Output = ();
    fn poll(mut self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<()> {
        if self.0 {
            Poll::Ready(())
        } else {
            self.0 = true;
            Poll::Pending
        }
    }
}

fn engine() -> Result<Engine, String> {
    let mut c = Config::new();
    c.consume_fuel(true);
    c.memory_may_move(false);
    c.memory_reservation(4 << 30);
    c.async_stack_size(2 << 20);
    c.max_wasm_stack(1 << 20);
    Engine::new(&c).map_err(|e| e.to_string())
}

/// Updates the RAM pointer and fuel checkpoint at the start of a console call,
/// charges the call, and returns the hardware.
fn enter<'a>(caller: &mut Caller<'_, Data>) -> std::sync::MutexGuard<'a, Hw> {
    let fuel = caller.get_fuel().unwrap_or(0);
    let charge = CALL_CYCLES / hw::CYCLES_PER_OP;
    let _ = caller.set_fuel(fuel.saturating_sub(charge));
    let used = caller.data().fuel_frame.saturating_sub(fuel) + charge;
    let ram = match caller.data().memory {
        Some(m) => (m.data_ptr(&*caller) as usize, m.data_size(&*caller)),
        None => (0, 0),
    };
    let hw = caller.data().hw.clone();
    // The guard outlives the Arc clone, which is fine: the Arc in Data lives
    // as long as the store.
    let hw: &'a Mutex<Hw> = unsafe { &*Arc::as_ptr(&hw) };
    let mut g = hw.lock().unwrap();
    g.used = used;
    g.ram = ram;
    g
}

fn read_str(ram: &[u8], ptr: u32, len: u32) -> String {
    let (a, n) = (ptr as usize, (len as usize).min(4096));
    ram.get(a..a + n).map(|b| String::from_utf8_lossy(b).into_owned()).unwrap_or_default()
}

fn safe_name(s: &str) -> Option<String> {
    let ok = !s.is_empty() && s.len() <= 64 && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) && !s.starts_with('.');
    ok.then(|| s.to_string())
}

impl Game {
    pub fn load(wasm: &[u8], hw: Hw) -> Result<Game, String> {
        let engine = engine()?;
        let module = Module::new(&engine, wasm).map_err(|e| format!("The game could not be loaded: {}", e))?;
        let hw = Arc::new(Mutex::new(hw));
        let mut linker: Linker<Data> = Linker::new(&engine);
        define(&mut linker).map_err(|e| e.to_string())?;
        let data = Data {
            hw: hw.clone(),
            limits: StoreLimitsBuilder::new().memory_size(hw::GAME_RAM).instances(1).tables(8).memories(1).build(),
            memory: None,
            fuel_frame: FUEL,
        };
        let mut store = Store::new(&engine, data);
        store.limiter(|d| &mut d.limits);
        store.set_fuel(FUEL).map_err(|e| e.to_string())?;
        store.fuel_async_yield_interval(Some(SLICE)).map_err(|e| e.to_string())?;
        let fut: GameFuture = Box::pin(async move {
            let inst = linker.instantiate_async(&mut store, &module).await.map_err(|e| format!("The game could not start: {}", e))?;
            let mem = inst.get_memory(&mut store, "memory").ok_or("The game has no memory export")?;
            store.data_mut().memory = Some(mem);
            let main = inst
                .get_typed_func::<(), ()>(&mut store, "tandem_main")
                .map_err(|_| "The game has no tandem_main".to_string())?;
            let r = main.call_async(&mut store, ()).await;
            let exit = store.data().hw.lock().unwrap().exit;
            match r {
                Ok(()) => Ok(()),
                Err(_) if exit => Ok(()),
                Err(e) => Err(format!("{:?}", e)),
            }
        });
        Ok(Game { hw, fut: Some(fut), state: State::Running, perf: Perf::default() })
    }

    /// Runs one 60 Hz frame of console time.
    pub fn frame(&mut self, pad: PadState) {
        {
            let mut hw = self.hw.lock().unwrap();
            hw.pad = pad;
            hw.vsync = false;
            hw.used = 0;
            hw.gpu.stats = gpu::Stats::default();
        }
        let flips_before = self.hw.lock().unwrap().gpu.flips;
        // The fuel checkpoint is relative to the frame: Data::fuel_frame is
        // reset through a console call; here we track the frame's start.
        if let Some(fut) = &mut self.fut {
            let waker = Waker::noop();
            let mut cx = Context::from_waker(waker);
            let mut first = true;
            loop {
                if first {
                    FRAME_RESET.with(|f| f.set(true));
                    first = false;
                }
                match fut.as_mut().poll(&mut cx) {
                    Poll::Ready(r) => {
                        self.state = match r {
                            Ok(()) => State::Exited,
                            Err(e) => State::Crashed(e),
                        };
                        self.fut = None;
                        break;
                    }
                    Poll::Pending => {
                        let mut hw = self.hw.lock().unwrap();
                        if hw.vsync {
                            break;
                        }
                        // A fuel slice went by without a console call.
                        hw.used += SLICE;
                        if hw.now() >= hw::FRAME_CYCLES {
                            break;
                        }
                    }
                }
            }
        }
        let mut hw = self.hw.lock().unwrap();
        let cpu_used = hw.now();
        let ram = hw.ram();
        // The GPU finishes what it can in the rest of the frame.
        hw.gpu.contention = if hw.conduit.busy() { 1.15 } else { 1.0 };
        hw.gpu.run(ram, hw::FRAME_CYCLES);
        let gpu_end = hw.gpu.clock;
        hw.gpu.stats.busy = gpu_end.min(hw::FRAME_CYCLES);
        hw.gpu.clock = gpu_end.saturating_sub(hw::FRAME_CYCLES);
        hw.frame_start += hw::FRAME_CYCLES;
        let now = hw.frame_start;
        hw.conduit.update(now, ram);
        hw.chorus.mix(ram);
        hw.frame += 1;
        // the pad refreshes its LCD at 30 Hz
        if hw.frame % (60 / lumen::lcd::HZ as u64) == 0 {
            if let Some(f) = hw.lcd_next.take() {
                hw.lcd = f;
            }
        }
        let flipped = hw.gpu.flips > flips_before;
        let p = &mut self.perf;
        p.cpu = cpu_used as f32 / hw::FRAME_CYCLES as f32;
        p.gpu = hw.gpu.stats.busy as f32 / hw::FRAME_CYCLES as f32;
        let pending = if hw.gpu.ring_size > 0 { (hw.gpu.put + hw.gpu.ring_size - hw.gpu.get) % hw.gpu.ring_size } else { 0 };
        p.fifo = pending as f32 / hw.gpu.ring_size.max(1) as f32;
        p.ram = hw.ram.1;
        p.frames += 1;
        if !flipped && hw.gpu.flips > 0 {
            p.dropped += 1;
        }
        p.triangles = hw.gpu.stats.triangles;
        p.pixels = hw.gpu.stats.pixels;
        p.voices = hw.chorus.active();
        p.disc = hw.conduit.busy();
    }
}

thread_local! {
    static FRAME_RESET: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// At the first console call of a frame, the frame's fuel baseline moves to
/// where the game is now, less what it used before that call this frame.
fn frame_baseline(caller: &mut Caller<'_, Data>) {
    if FRAME_RESET.with(|f| f.replace(false)) {
        let fuel = caller.get_fuel().unwrap_or(0);
        let used = caller.data().hw.lock().unwrap().used;
        caller.data_mut().fuel_frame = fuel + used;
    }
}

macro_rules! sync {
    ($l:expr, $name:literal, |$c:ident, $hw:ident $(, $a:ident : $t:ty)*| $body:expr) => {
        $l.func_wrap("tandem", $name, |mut $c: Caller<'_, Data>, $($a: $t),*| {
            frame_baseline(&mut $c);
            #[allow(unused_mut)]
            let mut $hw = enter(&mut $c);
            $body
        })?;
    };
}

fn define(l: &mut Linker<Data>) -> wasmtime::Result<()> {
    // ---- system
    sync!(l, "sys_log", |c, hw, ptr: u32, len: u32| {
        let s = read_str(hw.ram(), ptr, len);
        eprintln!("[game] {}", s);
        hw.log.push(s);
        if hw.log.len() > 200 {
            hw.log.remove(0);
        }
    });
    sync!(l, "sys_frame", |c, hw| hw.frame as i64);
    sync!(l, "sys_cycles", |c, hw| hw.now() as i64);
    sync!(l, "sys_time", |c, hw| hw.unix_time + (hw.frame / 60) as i64);
    sync!(l, "sys_source", |c, hw| hw.conduit.medium.code());
    sync!(l, "sys_bay_b", |c, hw| hw.bay_b);
    l.func_wrap("tandem", "sys_exit", |c: Caller<'_, Data>| -> wasmtime::Result<()> {
        c.data().hw.lock().unwrap().exit = true;
        Err(wasmtime::format_err!("exit"))
    })?;
    l.func_wrap_async("tandem", "vsync", |mut c: Caller<'_, Data>, (): ()| {
        frame_baseline(&mut c);
        {
            let mut hw = enter(&mut c);
            hw.vsync = true;
        }
        Box::new(async move {
            YieldOnce(false).await;
        })
    })?;

    // ---- controller
    sync!(l, "pad_buttons", |c, hw, port: u32| if port == 0 { hw.pad.buttons as i32 } else { 0 });
    sync!(l, "pad_axis", |c, hw, port: u32, axis: u32| if port == 0 { hw.pad.axes.get(axis as usize).copied().unwrap_or(0) } else { 0 });

    // ---- Lumen
    sync!(l, "gpu_init", |c, hw, addr: u32, size: u32| hw.gpu.init_ring(addr, size) as i32);
    sync!(l, "gpu_put", |c, hw, offset: u32| {
        let now = hw.now();
        let ram = hw.ram();
        if hw.gpu.ring_size > 0 {
            if hw.gpu.idle() {
                hw.gpu.clock = hw.gpu.clock.max(now);
            }
            hw.gpu.put = (offset % hw.gpu.ring_size) & !3;
            hw.gpu.contention = if hw.conduit.busy() { 1.15 } else { 1.0 };
            hw.gpu.run(ram, now);
        }
    });
    sync!(l, "gpu_get", |c, hw| {
        let now = hw.now();
        let ram = hw.ram();
        hw.gpu.run(ram, now);
        hw.gpu.get as i32
    });
    sync!(l, "gpu_fence", |c, hw| {
        let now = hw.now();
        let ram = hw.ram();
        hw.gpu.run(ram, now);
        hw.gpu.fence as i32
    });

    // ---- Chorus
    sync!(l, "snd_play", |c, hw, v: u32, addr: u32, len: u32, fmt: u32, rate: u32, flags: u32, loop_start: u32| {
        hw.chorus.play(v, addr, len, fmt, rate, flags, loop_start) as i32
    });
    sync!(l, "snd_set", |c, hw, v: u32, vol: f32, pan: f32, pitch: f32| hw.chorus.set(v, vol, pan, pitch));
    sync!(l, "snd_stop", |c, hw, v: u32| hw.chorus.stop(v));
    sync!(l, "snd_pos", |c, hw, v: u32| hw.chorus.position(v));

    // ---- Bay A and the Conduit
    sync!(l, "disc_open", |c, hw, ptr: u32, len: u32| {
        let p = read_str(hw.ram(), ptr, len);
        hw.conduit.disc.find(&p).map(|i| i as i32).unwrap_or(-1)
    });
    sync!(l, "disc_size", |c, hw, file: i32| {
        hw.conduit.disc.files.get(file.max(0) as usize).filter(|_| file >= 0).map(|f| f.size as i32).unwrap_or(-1)
    });
    sync!(l, "conduit_read", |c, hw, ch: u32, file: i32, offset: u32, dest: u32, len: u32, flags: u32| {
        let now = hw.frame_start + hw.now();
        hw.conduit.read(now, ch, file, offset, dest, len, flags)
    });
    sync!(l, "conduit_status", |c, hw, ch: u32| {
        let now = hw.frame_start + hw.now();
        let ram = hw.ram();
        hw.conduit.update(now, ram);
        hw.conduit.status(ch)
    });
    sync!(l, "conduit_result", |c, hw, ch: u32| hw.conduit.result(ch) as i32);

    // ---- Bay A state and the CD input
    sync!(l, "bay_state", |c, hw| hw.bay);
    sync!(l, "bay_changes", |c, hw| hw.bay_changes);
    sync!(l, "cd_tracks", |c, hw| hw.cd.as_ref().map(|p| p.tracks.len() as i32).unwrap_or(0));
    sync!(l, "cd_track_length", |c, hw, t: u32| hw.cd.as_ref().and_then(|p| p.tracks.get(t as usize)).map(|t| t.seconds()).unwrap_or(0.0));
    sync!(l, "cd_play", |c, hw, t: u32| {
        let Some(p) = &mut hw.cd else { return -1 };
        if t as usize >= p.tracks.len() {
            return -1;
        }
        p.play(t as usize);
        0
    });
    sync!(l, "cd_stop", |c, hw| {
        if let Some(p) = &mut hw.cd {
            p.stop();
        }
    });
    sync!(l, "cd_volume", |c, hw, v: f32| hw.chorus.cd_volume = v.clamp(0.0, 1.0));
    sync!(l, "cd_track", |c, hw| hw.cd.as_ref().and_then(|p| p.position()).map(|p| p.0 as i32).unwrap_or(-1));
    sync!(l, "cd_time", |c, hw| hw.cd.as_ref().and_then(|p| p.position()).map(|p| p.1).unwrap_or(0.0));

    // ---- saves (internal flash)
    sync!(l, "save_write", |c, hw, np: u32, nl: u32, ptr: u32, len: u32| {
        let ram = hw.ram();
        let Some(name) = safe_name(&read_str(ram, np, nl)) else { return -1 };
        let Some(data) = ram.get(ptr as usize..(ptr as usize).saturating_add(len as usize)) else { return -1 };
        let dir = hw.saves.join(&hw.game_id);
        let used = crate::profiles::dir_size(&hw.saves);
        let old = std::fs::metadata(dir.join(format!("{}.bin", name))).map(|m| m.len()).unwrap_or(0);
        if used - old.min(used) + len as u64 > hw::FLASH {
            return -2;
        }
        if std::fs::create_dir_all(&dir).is_err() {
            return -1;
        }
        let _ = std::fs::write(dir.join("save.toml"), format!("title = {:?}\n", hw.title));
        match std::fs::write(dir.join(format!("{}.bin", name)), data) {
            Ok(()) => len as i32,
            Err(_) => -1,
        }
    });
    // ---- controller LCD
    sync!(l, "lcd_present", |c, hw, ptr: u32| {
        let ram = hw.ram();
        let ok = match ram.get(ptr as usize..ptr as usize + lumen::lcd::BYTES) {
            Some(src) => {
                hw.lcd_next = Some(src.to_vec());
                hw.lcd_used = true;
                1
            }
            None => 0,
        };
        drop(hw);
        let fuel = c.get_fuel().unwrap_or(0);
        let _ = c.set_fuel(fuel.saturating_sub(lumen::lcd::PRESENT_CYCLES / hw::CYCLES_PER_OP));
        ok
    });
    sync!(l, "save_read", |c, hw, np: u32, nl: u32, ptr: u32, cap: u32| {
        let ram = hw.ram();
        let Some(name) = safe_name(&read_str(ram, np, nl)) else { return -1 };
        let Ok(data) = std::fs::read(hw.saves.join(&hw.game_id).join(format!("{}.bin", name))) else { return -1 };
        let n = data.len().min(cap as usize);
        match ram.get_mut(ptr as usize..ptr as usize + n) {
            Some(dst) => {
                dst.copy_from_slice(&data[..n]);
                data.len() as i32
            }
            None => -1,
        }
    });
    Ok(())
}
