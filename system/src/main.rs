//! Intella Tandem: the console's system software and hardware simulation.
//!
//! Launching the app is pressing the console's power button.
//!
//!     intella-tandem              fullscreen, as the TV
//!     intella-tandem --windowed   in a window (for development)
//!     intella-tandem --bay-a PATH  use a device, disc image or folder as Bay A
//!     intella-tandem --list-shelf  the discs the virtual tray can insert
//!     intella-tandem --identify X  name an audio CD (drive or .cue) via MusicBrainz
//!                                 (default: the computer's own drive)
//!     intella-tandem --capture DIR
//!                                 headless: run a scripted session and write
//!                                 framebuffer PNGs to DIR (no display needed)
//!
//! Environment: TANDEM_HOUR=17.5 pins the home screen's clock (for testing).

mod art;
mod audio;
mod cdaudio;
mod cdinfo;
mod cue;
mod cdscreen;
mod visualiser;
mod config;
mod drive;
mod dvd;
mod gamescreen;
mod gfx;
mod host;
mod home;
mod input;
mod lcd;
mod music;
mod padgrab;
mod pages;
mod pcgames;
mod pcscreen;
mod profiles;
mod quick;
mod runtime;
mod setup;
mod shelfview;
mod shell;
mod store;
mod storescreen;
mod ui;
mod video;

use std::sync::Arc;
use std::time::{Duration, Instant};

use tiny_skia::Pixmap;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition};
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::ModifiersState;
use winit::window::{Fullscreen, Window, WindowId};

use audio::{Audio, AudioDevice};
use config::Console;
use gfx::{H, W};
use input::{Action, Input};
use shell::Shell;
use video::Video;

struct App {
    windowed: bool,
    video: Option<Video>,
    shell: Shell,
    input: Input,
    _audio: AudioDevice,
    pix: Pixmap,
    start: Instant,
    last: Instant,
    cursor: PhysicalPosition<f64>,
    cursor_shown_until: Option<Instant>,
    modifiers: ModifiersState,
    /// The controller LCD's own window (LCD setting "In its own window").
    lcd_video: Option<Video>,
    lcd_pix: Pixmap,
    /// The player closed the LCD window during this game.
    lcd_closed: bool,
    /// Inside gamescope: the window's role over PC games (host.rs).
    host: Option<host::Host>,
    /// The controllers, taken from a PC game while the menu is over it.
    pad_grab: Option<Option<padgrab::PadGrab>>,
}

impl App {
    /// Map a window position to framebuffer pixels (the 4:3 picture area).
    fn to_framebuffer(&self, p: PhysicalPosition<f64>) -> Option<(i16, i16)> {
        let size = self.video.as_ref()?.window.inner_size();
        let (sw, sh) = (size.width as f64, size.height as f64);
        let scale = (sw / W as f64).min(sh / H as f64);
        let (sx, sy) = match self.shell.console.picture {
            config::Picture::Standard => (scale, scale),
            config::Picture::Stretch => (sw / W as f64, sh / H as f64),
        };
        let (ox, oy) = ((sw - W as f64 * sx) / 2.0, (sh - H as f64 * sy) / 2.0);
        let (x, y) = ((p.x - ox) / sx, (p.y - oy) / sy);
        if x < 0.0 || y < 0.0 || x >= W as f64 || y >= H as f64 {
            return None;
        }
        Some((x as i16, y as i16))
    }

    fn show_cursor(&mut self) {
        if let Some(v) = &self.video {
            v.window.set_cursor_visible(true);
        }
        self.cursor_shown_until = Some(Instant::now() + Duration::from_millis(2500));
    }

    fn frame(&mut self, event_loop: &ActiveEventLoop) {
        let now = Instant::now();
        let dt = (now - self.last).as_secs_f32().min(0.1);
        self.last = now;

        if self.cursor_shown_until.is_some_and(|t| now >= t) {
            self.cursor_shown_until = None;
            if let Some(v) = &self.video {
                v.window.set_cursor_visible(false);
            }
        }

        let c = &self.shell.console;
        self.input.swap_buttons = c.swap_buttons;
        self.input.dead_zone = c.dead_zone as f32 / 100.0;
        self.input.text_mode = self.shell.text_entry();
        self.input.poll();
        self.shell.pads = self.input.pad_names();
        self.shell.pad = self.input.pad_state();
        let mut actions = self.input.take();
        // Over a PC game the menu takes the controllers from it (see host.rs).
        let role = self.shell.host_role();
        if role == host::Role::Menu {
            let g = self.pad_grab.get_or_insert_with(padgrab::PadGrab::grab);
            if let Some(g) = g {
                g.swap_buttons = self.input.swap_buttons;
                actions.extend(g.poll());
            }
        } else {
            self.pad_grab = None;
        }
        self.shell.update(dt, &actions);
        if self.shell.quit {
            event_loop.exit();
            return;
        }
        if std::mem::take(&mut self.shell.focus_request) {
            if let Some(v) = &self.video {
                v.window.focus_window();
                v.window.request_user_attention(Some(winit::window::UserAttentionType::Informational));
            }
        }
        if std::mem::take(&mut self.shell.toggle_fullscreen) {
            if let Some(v) = &self.video {
                let fs = v.window.fullscreen().is_some();
                v.window.set_fullscreen(if fs { None } else { Some(Fullscreen::Borderless(None)) });
            }
        }
        let role = self.shell.host_role();
        if let Some(h) = &mut self.host {
            h.set(role);
        }
        let t = (now - self.start).as_secs_f32();
        if role == host::Role::Hidden && self.host.is_some() {
            // the game has the screen: don't compete with it for the GPU
            self.lcd_window(event_loop, t);
            return;
        }
        if let Some(v) = &mut self.video {
            v.overlay = role == host::Role::Menu && self.host.is_some();
        }
        self.shell.draw(&mut self.pix);
        let c = &self.shell.console;
        let (signal, crt, picture) = (c.signal, c.crt, c.picture);
        if let Some(v) = &mut self.video {
            v.present(self.pix.data(), signal, crt, picture, t);
        }
        self.lcd_window(event_loop, t);
    }

    /// Shows the controller LCD in its own window while a game drives it.
    fn lcd_window(&mut self, event_loop: &ActiveEventLoop, t: f32) {
        let frame = if self.shell.console.lcd == config::LcdMode::Window { self.shell.lcd() } else { None };
        let Some(frame) = frame else {
            self.lcd_video = None;
            if self.shell.lcd().is_none() {
                self.lcd_closed = false;
            }
            return;
        };
        if self.lcd_closed {
            return;
        }
        if self.lcd_video.is_none() {
            let attrs = Window::default_attributes().with_title("Tandem Controller LCD").with_inner_size(LogicalSize::new(480.0, 360.0));
            let Ok(window) = event_loop.create_window(attrs) else {
                self.lcd_closed = true;
                return;
            };
            match pollster::block_on(Video::new(Arc::new(window), event_loop.owned_display_handle())) {
                Ok(v) => self.lcd_video = Some(v),
                Err(e) => {
                    eprintln!("lcd window: {e}");
                    self.lcd_closed = true;
                    return;
                }
            }
        }
        lcd::draw_window(&mut self.lcd_pix, &frame);
        if let Some(v) = &mut self.lcd_video {
            v.present(self.lcd_pix.data(), config::Signal::Digital, config::Crt::Off, config::Picture::Standard, t);
        }
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.video.is_some() {
            return;
        }
        let mut attrs = Window::default_attributes()
            .with_title("Intella Tandem")
            .with_inner_size(LogicalSize::new(1280.0, 960.0));
        if !self.windowed {
            attrs = attrs.with_fullscreen(Some(Fullscreen::Borderless(None)));
        }
        if host::inside_gamescope() {
            // drawn over games at times, so with an alpha channel
            attrs = attrs.with_transparent(true);
        }
        let window = Arc::new(event_loop.create_window(attrs).expect("create window"));
        if host::inside_gamescope() {
            use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
            let xid = window.window_handle().ok().and_then(|h| match h.as_raw() {
                RawWindowHandle::Xlib(x) => Some(x.window as u32),
                RawWindowHandle::Xcb(x) => Some(x.window.get()),
                _ => None,
            });
            self.host = xid.and_then(host::Host::new);
            if self.host.is_none() {
                eprintln!("gamescope: the console's window isn't an X11 window; PC games will cover it");
            }
        }
        window.set_cursor_visible(false);
        match pollster::block_on(Video::new(window, event_loop.owned_display_handle())) {
            Ok(v) => self.video = Some(v),
            Err(e) => {
                eprintln!("video: could not start ({e})");
                event_loop.exit();
            }
        }
        self.start = Instant::now();
        self.last = self.start;
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if self.lcd_video.as_ref().is_some_and(|v| v.window.id() == id) {
            match event {
                WindowEvent::CloseRequested => {
                    self.lcd_video = None;
                    self.lcd_closed = true;
                }
                WindowEvent::Resized(size) => {
                    if let Some(v) = &mut self.lcd_video {
                        v.resize(size.width, size.height);
                    }
                }
                WindowEvent::KeyboardInput { event, .. } => self.input.key(&event),
                _ => {}
            }
            return;
        }
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => {
                if let Some(v) = &mut self.video {
                    v.resize(size.width, size.height);
                }
            }
            WindowEvent::ModifiersChanged(m) => self.modifiers = m.state(),
            WindowEvent::KeyboardInput { event, .. } => self.input.key(&event),
            WindowEvent::CursorMoved { position, .. } => {
                if (position.x - self.cursor.x).abs() + (position.y - self.cursor.y).abs() > 2.0 {
                    self.show_cursor();
                }
                self.cursor = position;
            }
            WindowEvent::MouseInput { state: ElementState::Pressed, button, .. } => {
                self.show_cursor();
                match button {
                    MouseButton::Left => {
                        if let Some((x, y)) = self.to_framebuffer(self.cursor) {
                            self.input.queue.push(Action::Click(x, y));
                        }
                    }
                    MouseButton::Right | MouseButton::Back => self.input.queue.push(Action::Back),
                    _ => {}
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let (dx, dy) = match delta {
                    MouseScrollDelta::LineDelta(x, y) => (x, y),
                    MouseScrollDelta::PixelDelta(p) => (p.x as f32 / 40.0, p.y as f32 / 40.0),
                };
                if self.modifiers.shift_key() {
                    self.input.wheel(dy, true);
                } else if dx.abs() > dy.abs() {
                    self.input.wheel(-dx, true);
                } else {
                    self.input.wheel(dy, false);
                }
            }
            WindowEvent::RedrawRequested => self.frame(event_loop),
            _ => {}
        }
    }

    fn about_to_wait(&mut self, _event_loop: &ActiveEventLoop) {
        if let Some(v) = &self.video {
            v.window.request_redraw();
        }
    }
}

fn fake_hour() -> Option<f32> {
    std::env::var("TANDEM_HOUR").ok().and_then(|s| s.parse().ok())
}

/// Headless scripted session: boot, first-boot setup, home, settings, quick
/// menu and power off; save frames. Uses a fresh console under DIR/home.
fn capture(dir: &str) {
    std::fs::create_dir_all(dir).expect("create capture dir");
    let home = std::path::Path::new(dir).join("home");
    let _ = std::fs::remove_dir_all(&home);
    std::env::set_var("TANDEM_HOME", &home);
    if let Some(g) = std::env::var("TANDEM_GLYPHS").ok().and_then(|g| g.parse().ok()) {
        ui::GLYPHS.store(g, std::sync::atomic::Ordering::Relaxed);
    }
    let drive = match std::env::var_os("TANDEM_BAY_A") {
        Some(p) => drive::Drive::start(Some(p.into())),
        None => drive::Drive::none(),
    };
    let (audio, mut mixer) = Audio::offline();
    let which = std::env::var("TANDEM_SCRIPT").unwrap_or_default();
    let mut console = Console::default();
    if which == "store" || which == "install" {
        // a Slim with the HDD module, on cable, browsing a local catalogue
        console.model = config::Model::TandemSlim;
        console.bay_b = config::BayB::Hdd;
        console.net_profile = config::NetProfile::Cable;
        if let Ok(s) = std::env::var("TANDEM_STORE") {
            console.store_repos = vec![s];
        }
    }
    let mut shell = Shell::new(console, audio, fake_hour(), drive);
    let mut pix = Pixmap::new(W, H).unwrap();
    use Action::*;
    enum S {
        Wait(f32),
        /// Wait in real time too (for the drive thread).
        Real(f32),
        Do(Action),
        Type(&'static str),
        Shot(&'static str),
    }
    use S::*;
    let setup = [
        Wait(9.5), Do(Confirm), Wait(0.3), Do(Confirm), Wait(0.3), Do(Confirm), Wait(0.3), Do(Confirm), Wait(0.3),
        Do(Confirm), Wait(0.3), Type("Evie"), Do(Start), Wait(0.3), Do(Confirm), Wait(0.3), Do(Confirm), Wait(0.3),
        Do(Confirm), Wait(0.5),
    ];
    let media = [
        Real(1.5), Wait(1.0), Shot("m01_home_disc_notification"), Do(Left), Do(Left), Wait(0.6), Shot("m02_music_cd"),
        Do(Confirm), Real(0.5), Wait(3.0), Shot("m03_cd_player_playing"), Do(Down), Do(Down), Wait(0.3), Do(Confirm),
        Real(0.4), Wait(2.0), Do(Start), Wait(0.3), Shot("m04_cd_track3_repeat"), Do(Confirm), Wait(0.5), Shot("m05_cd_paused"),
        Do(Confirm), Do(Back), Wait(0.8), Shot("m06_now_playing_in_menu"),
    ];
    let viz = [
        Real(1.5), Wait(1.0), Do(Left), Do(Left), Wait(0.6), Do(Confirm), Real(0.5), Wait(3.0), Real(0.5),
        Wait(2.0), Shot("v01_cd_player_halo"), Do(Alt), Real(0.5), Wait(2.0), Shot("v02_spectrum"),
        Do(Alt), Real(0.5), Wait(2.0), Shot("v03_phosphor"), Do(Alt), Real(0.5), Wait(3.0), Shot("v04_halo"),
        Do(Alt), Real(0.5), Wait(3.0), Shot("v05_horizon"),
    ];
    let dvd = [
        Real(1.5), Wait(1.0), Do(Left), Wait(0.6), Shot("d01_video_dvd"), Do(Confirm), Real(3.0), Wait(1.5),
        Shot("d02_dvd_playing"), Real(1.0), Wait(2.0), Do(Confirm), Wait(0.2), Shot("d03_dvd_paused_osd"), Do(Confirm),
        Do(Right), Real(2.0), Wait(1.0), Shot("d04_dvd_skipped"), Do(Back), Wait(0.8), Shot("d05_back_home"),
    ];
    let store = [
        Real(0.5), Wait(1.0), Do(Right), Wait(0.7), Shot("s01_home_store"), Do(Confirm), Real(1.0), Wait(0.5),
        Shot("s02_store"), Do(Confirm), Wait(0.4), Shot("s03_download_dialog"), Do(Confirm), Real(1.0), Wait(3.0),
        Shot("s04_downloading"), Do(Back), Wait(0.5), Do(Down), Wait(0.5), Shot("s05_downloads_item"), Real(1.0), Wait(8.0),
        Real(1.0), Wait(0.5), Shot("s06_installed_toast"), Do(Left), Wait(0.5), Do(Down), Wait(0.6), Shot("s07_games_installed"),
        Do(Confirm), Wait(3.0), Real(2.0), Wait(1.0), Shot("s08_running_from_hdd"),
    ];
    let install = [
        Real(1.5), Wait(1.0), Do(Down), Wait(0.6), Shot("i01_install_item"), Do(Confirm), Real(0.3), Wait(0.2),
        Shot("i02_copying"), Real(1.0), Wait(1.0), Shot("i03_installed"), Do(Down), Wait(0.6), Shot("i04_games"),
    ];
    // the disc shelf: browse it, put an album in, come back, eject it
    let tray = [
        Real(0.5), Wait(1.0), Do(Home), Wait(0.5), Shot("t01_quick_menu"), Do(Confirm), Real(1.5), Wait(0.6),
        Shot("t02_shelf_games"), Do(Right), Wait(0.5), Shot("t03_next_game"), Do(Down), Wait(0.5), Shot("t04_music"),
        Do(Right), Wait(0.5), Shot("t05_album"), Do(Confirm), Wait(0.3), Shot("t06_tray_out"), Wait(0.35),
        Shot("t07_disc_to_tray"), Wait(0.6), Shot("t08_reading"), Real(2.5), Wait(1.0), Shot("t09_home_after"),
        Do(Home), Wait(0.4), Do(Confirm), Real(0.5), Wait(0.6), Shot("t10_in_bay"), Do(Alt), Wait(0.45),
        Shot("t11_eject"), Wait(1.0), Do(Down), Wait(0.5), Shot("t12_video"),
    ];
    // the PC library: browse it, start a game, come back when it closes
    let pc = [
        Real(0.5), Wait(1.0), Do(Down), Do(Down), Wait(0.6), Shot("p01_home_item"), Do(Confirm), Real(1.0), Wait(0.6),
        Shot("p02_library"), Do(Down), Wait(0.5), Shot("p03_minecraft"), Do(Right), Wait(0.4), Do(Confirm), Real(1.5),
        Wait(0.3), Shot("p04_playing"), Real(5.0), Wait(0.6), Shot("p05_back"),
    ];
    let main_script = [
        Wait(1.3), Shot("01_boot_logo_in"), Wait(1.7), Shot("02_boot_logo"),
        Wait(4.6), Shot("03_setup_hardware"), Wait(2.0), Do(Confirm), Wait(0.5), Shot("04_setup_language"),
        Do(Confirm), Wait(0.3), Do(Up), Wait(0.5), Shot("05_setup_cable_svideo"), Do(Down), Wait(0.2), Do(Confirm),
        Wait(0.4), Shot("06_setup_test_card"), Do(Confirm), Wait(0.5), Shot("07_setup_clock"), Do(Confirm),
        Wait(0.4), Type("Evie"), Wait(0.3), Shot("08_setup_name"), Do(Start), Wait(0.3), Do(Down), Do(Down),
        Wait(0.5), Shot("09_setup_avatar"), Do(Confirm), Wait(0.2), Do(Down), Do(Down), Do(Down), Wait(0.4),
        Shot("10_setup_colour"), Do(Confirm), Wait(0.5), Shot("11_setup_done"), Do(Confirm),
        Wait(1.0), Shot("12_home_signed_in"), Wait(4.0),
        Do(Left), Do(Left), Wait(0.7), Shot("13_home_system"), Do(Down), Do(Down), Wait(0.5), Do(Confirm),
        Wait(0.6), Shot("14_display_settings"), Do(Confirm), Wait(0.2), Do(Up), Do(Up), Wait(0.4),
        Shot("15_cable_picker"), Do(Back), Do(Down), Do(Down), Do(Down), Do(Confirm), Wait(0.5), Shot("16_test_card"),
        Do(Back), Do(Back), Wait(0.5), Do(Up), Do(Up), Wait(0.4), Do(Confirm), Wait(0.6), Shot("17_profiles"),
        Do(Confirm), Wait(0.6), Shot("18_profile_edit"), Do(Back), Do(Down), Do(Confirm), Wait(0.5), Type("Sam"),
        Wait(0.3), Shot("19_new_profile_osk"), Do(Start), Wait(0.8), Shot("20_profile_created"), Do(Back),
        Wait(0.6), Do(Home), Wait(0.5), Shot("21_quick_menu"), Do(Down), Do(Confirm), Wait(0.4), Shot("22_quick_switch"),
        Do(Down), Do(Confirm), Wait(0.8), Shot("23_switched"), Wait(4.5), Do(Down), Do(Down), Do(Down),
        Do(Down), Do(Down), Do(Down), Do(Down), Wait(0.5), Do(Confirm), Wait(0.6), Shot("24_hardware"), Do(Confirm), Wait(0.2), Do(Down),
        Do(Down), Wait(0.3), Shot("25_bay_b_picker"), Do(Confirm), Wait(0.4), Shot("26_power_cycle_dialog"),
        Do(Left), Do(Confirm), Wait(0.12), Shot("27_power_off_squash"), Wait(0.3), Shot("28_power_off_line"),
        Wait(1.3), Wait(6.0), Shot("29_rebooted_home"), Do(HostMenu), Wait(0.2), Shot("30_host_menu"), Do(Back),
        Do(Home), Wait(0.3), Do(Up), Do(Down), Do(Down), Do(Down), Do(Confirm), Wait(2.5), Shot("31_screensaver"),
    ];
    let script: Vec<S> = match which.as_str() {
        "media" => setup.into_iter().chain(media).collect(),
        "dvd" => setup.into_iter().chain(dvd).collect(),
        "viz" => setup.into_iter().chain(viz).collect(),
        "store" => setup.into_iter().chain(store).collect(),
        "install" => setup.into_iter().chain(install).collect(),
        "tray" => setup.into_iter().chain(tray).collect(),
        "pc" => setup.into_iter().chain(pc).collect(),
        _ => main_script.into_iter().collect(),
    };
    let dt = 1.0 / 60.0;
    for step in script {
        match step {
            Wait(secs) => {
                let mut t = 0.0;
                while t < secs {
                    shell.update(dt, &[]);
                    mixer.run(dt);
                    shell.draw(&mut pix);
                    t += dt;
                }
            }
            Real(secs) => {
                let mut t = 0.0;
                while t < secs {
                    std::thread::sleep(std::time::Duration::from_secs_f32(dt));
                    shell.update(dt, &[]);
                    mixer.run(dt);
                    shell.draw(&mut pix);
                    t += dt;
                }
            }
            Do(a) => {
                shell.update(dt, &[a]);
                mixer.run(dt);
                shell.draw(&mut pix);
            }
            Type(text) => {
                for ch in text.chars() {
                    shell.update(dt, &[Char(ch)]);
                }
            }
            Shot(name) => {
                shell.draw(&mut pix);
                let path = format!("{dir}/{name}.png");
                pix.save_png(&path).expect("save png");
                println!("captured {path}");
            }
        }
    }
}

fn main() {
    let all: Vec<String> = std::env::args().collect();
    host::maybe_reexec(&all);
    let args: Vec<String> = all[1..].to_vec();
    if let Some(i) = args.iter().position(|a| a == "--capture") {
        capture(args.get(i + 1).map(String::as_str).unwrap_or("capture"));
        return;
    }
    if let Some(i) = args.iter().position(|a| a == "--run-game") {
        run_game(&args[i + 1..]);
        return;
    }
    if let Some(i) = args.iter().position(|a| a == "--identify") {
        // name an audio CD (a drive or a .cue) the way the CD player does
        let path = std::path::PathBuf::from(args.get(i + 1).cloned().unwrap_or_else(|| "/dev/sr0".into()));
        let (state, src) = drive::probe_path(&path);
        let drive::BayA::Loaded(drive::Disc::Audio { tracks }) = state else {
            eprintln!("{}: not an audio CD", path.display());
            std::process::exit(1);
        };
        let Some(id) = cdinfo::id_for(&src, &tracks) else {
            eprintln!("{}: no table of contents to identify (a folder of files is named by its tags)", path.display());
            std::process::exit(1);
        };
        println!("Disc ID  {id}");
        let slot = cdinfo::look_up(id);
        let found = loop {
            if let Some(f) = slot.lock().unwrap().take() {
                break f;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        };
        match found {
            Some(f) => {
                println!("Album    {}\nArtist   {}\nRelease  https://musicbrainz.org/release/{}", f.album, f.artist, f.release);
                for (i, t) in f.titles.iter().enumerate() {
                    println!("  {:02}  {t}", i + 1);
                }
                println!("Cover    {}", if f.cover.is_some() { "yes" } else { "none" });
            }
            None => println!("Not found (or offline)"),
        }
        return;
    }
    if args.iter().any(|a| a == "--list-shelf") {
        // what the quick menu's Bay A page would offer
        let d = drive::Drive::none();
        for disc in d.shelf() {
            println!("{:9} {:28} {:20} {:24} {:5} {}", disc.shelf, disc.label, disc.artist.as_deref().unwrap_or("-"), disc.kind, if disc.cover.is_some() { "cover" } else { "" }, disc.path.display());
        }
        return;
    }
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("intella-tandem [--windowed] [--bay-a DEVICE|IMAGE.iso|FOLDER] [--capture DIR] [--list-shelf] [--identify DEVICE|DISC.cue]");
        return;
    }
    let bay_a = args.iter().position(|a| a == "--bay-a").and_then(|i| args.get(i + 1)).map(std::path::PathBuf::from);
    let console = Console::load();
    if Console::path().is_some_and(|p| !p.exists()) {
        console.save();
    }
    let (audio, device) = Audio::open();
    let event_loop = EventLoop::new().expect("event loop");
    let mut app = App {
        windowed: args.iter().any(|a| a == "--windowed"),
        video: None,
        shell: Shell::new(console, audio, fake_hour(), drive::Drive::start(bay_a)),
        input: Input::new(true),
        _audio: device,
        pix: Pixmap::new(W, H).unwrap(),
        start: Instant::now(),
        last: Instant::now(),
        cursor: PhysicalPosition::new(0.0, 0.0),
        cursor_shown_until: None,
        modifiers: ModifiersState::default(),
        lcd_video: None,
        lcd_pix: Pixmap::new(640, 480).unwrap(),
        lcd_closed: false,
        host: None,
        pad_grab: None,
    };
    event_loop.run_app(&mut app).expect("run");
}

/// Developer tool: runs a game disc headless.
///
///     intella-tandem --run-game DISC FRAMES [SHOT_DIR]
///
/// Screenshots are taken every `TANDEM_SHOT_EVERY` frames (default 60).
/// `TANDEM_PAD` scripts the controller: `0-120:I,120-300:I+RIGHT`.
fn run_game(args: &[String]) {
    use crate::runtime::{PadState, State};
    let disc = std::path::PathBuf::from(args.first().map(String::as_str).unwrap_or("."));
    let frames: u64 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(300);
    let shots = args.get(2).map(std::path::PathBuf::from);
    let every: u64 = std::env::var("TANDEM_SHOT_EVERY").ok().and_then(|s| s.parse().ok()).unwrap_or(60);
    let script: Vec<(u64, u64, u32)> = std::env::var("TANDEM_PAD")
        .unwrap_or_default()
        .split(',')
        .filter_map(|part| {
            let (range, btns) = part.split_once(':')?;
            let (a, b) = range.split_once('-')?;
            let mut bits = 0;
            for n in btns.split('+') {
                use lumen::pad::*;
                bits |= match n.trim() {
                    "UP" => UP, "DOWN" => DOWN, "LEFT" => LEFT, "RIGHT" => RIGHT, "I" => I, "II" => II, "III" => III, "IV" => IV,
                    "L1" => L1, "R1" => R1, "L2" => L2, "R2" => R2, "START" => START, "SELECT" => SELECT,
                    "L3" => L3, "R3" => R3, "RLEFT" => 1 << 24, "RRIGHT" => 1 << 25, "RUP" => 1 << 26, "RDOWN" => 1 << 27, _ => 0,
                };
            }
            Some((a.parse().ok()?, b.parse().ok()?, bits))
        })
        .collect();
    // Bay A swaps during the run: "FRAME:open", "FRAME:empty", "FRAME:game"
    // (the game's own disc again) or "FRAME:PATH" (another disc or CD).
    let swaps: Vec<(u64, String)> = std::env::var("TANDEM_SWAP")
        .unwrap_or_default()
        .split(',')
        .filter_map(|p| p.split_once(':').and_then(|(f, w)| Some((f.parse().ok()?, w.to_string()))))
        .collect();
    let src = if disc.is_dir() { drive::Source::Folder(disc.clone()) } else { drive::Source::Image(disc.clone()) };
    let mut bay: (drive::BayA, Option<drive::Source>) = (drive::probe_path(&disc).0, Some(src.clone()));
    let text = drive::read_source_file(&src, "TANDEM.TOML").map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    let manifest: drive::GameManifest = toml::from_str(&text).unwrap_or_default();
    let (audio, mut offline) = audio::Audio::offline();
    let console = config::Console::default();
    let mut screen = gamescreen::GameScreen::new(&src, &manifest, &console, None, runtime::conduit::Medium::Disc);
    let mut text_r = gfx::Text::new();
    let mut pix = tiny_skia::Pixmap::new(640, 480).unwrap();
    if let Some(d) = &shots {
        let _ = std::fs::create_dir_all(d);
    }
    // skip the licence screen
    for _ in 0..140 {
        screen.tick(1.0 / 60.0, PadState::default(), &audio);
    }
    let start = std::time::Instant::now();
    for f in 0..frames {
        let bits = script.iter().filter(|s| f >= s.0 && f < s.1).fold(0, |a, s| a | s.2);
        let mut pad = PadState { buttons: bits, axes: [0; 6] };
        if bits & lumen::pad::LEFT != 0 { pad.axes[0] = -127; }
        if bits & lumen::pad::RIGHT != 0 { pad.axes[0] = 127; }
        if bits & (1 << 24) != 0 { pad.axes[2] = -127; }
        if bits & (1 << 25) != 0 { pad.axes[2] = 127; }
        if bits & (1 << 26) != 0 { pad.axes[3] = -127; }
        if bits & (1 << 27) != 0 { pad.axes[3] = 127; }
        pad.buttons &= 0xFF_FFFF;
        if bits & lumen::pad::UP != 0 { pad.axes[1] = -127; }
        if bits & lumen::pad::DOWN != 0 { pad.axes[1] = 127; }
        for (_, what) in swaps.iter().filter(|s| s.0 == f) {
            bay = match what.as_str() {
                "open" => (drive::BayA::TrayOpen, None),
                "empty" => (drive::BayA::Empty, None),
                "game" => (drive::probe_path(&disc).0, Some(src.clone())),
                p => {
                    let (b, s) = drive::probe_path(std::path::Path::new(p));
                    (b, Some(s))
                }
            };
            println!("frame {f}: Bay A now {:?}", std::mem::discriminant(&bay.0));
        }
        screen.sync_bay(&bay.0, bay.1.as_ref());
        if bits & lumen::pad::R2 != 0 { pad.axes[5] = 255; }
        screen.tick(1.0 / 60.0, pad, &audio);
        offline.run(1.0 / 60.0);
        if let (Some(d), true) = (&shots, (f + 1) % every == 0) {
            screen.draw(&mut pix, &mut text_r);
            let _ = pix.save_png(d.join(format!("f{:05}.png", f + 1)));
        }
        if let Some(p) = screen.perf() {
            if (f + 1) % every == 0 {
                println!("frame {:5}  cpu {:5.1}%  gpu {:5.1}%  fifo {:4.1}%  tris {:6}  px {:7}  voices {:2}  ram {:.1} MB  dropped {}",
                         f + 1, p.cpu * 100.0, p.gpu * 100.0, p.fifo * 100.0, p.triangles, p.pixels, p.voices, p.ram as f32 / 1048576.0, p.dropped);
            }
        }
        if screen.closed || screen.has_error() {
            break;
        }
    }
    if screen.has_error() {
        screen.draw(&mut pix, &mut text_r);
        if let Some(d) = &shots { let _ = pix.save_png(d.join("error.png")); }
        println!("game stopped with an error");
    }
    let el = start.elapsed().as_secs_f32();
    println!("{} frames in {:.2}s host time ({:.1} fps)", frames, el, frames as f32 / el);
    let pr: Vec<u64> = runtime::gpu::PROF.iter().map(|a| a.load(std::sync::atomic::Ordering::Relaxed)).collect();
    println!("gpu draws {:.2}s ({} draws, {:.1}/frame), raster {:.2}s", pr[0] as f64 / 1e9, pr[1], pr[1] as f64 / frames as f64, pr[2] as f64 / 1e9);
    let _ = State::Running;
}
