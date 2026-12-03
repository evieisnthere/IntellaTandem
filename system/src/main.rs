//! Intella Tandem: the console's system software and hardware simulation.
//!
//! Launching the app is pressing the console's power button.
//!
//!     intella-tandem              fullscreen, as the TV
//!     intella-tandem --windowed   in a window (for development)
//!     intella-tandem --capture DIR
//!                                 headless: run a scripted session and write
//!                                 framebuffer PNGs to DIR (no display needed)
//!
//! Environment: TANDEM_HOUR=17.5 pins the home screen's clock (for testing).

mod audio;
mod config;
mod gfx;
mod home;
mod input;
mod shell;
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
}

impl App {
    /// Map a window position to framebuffer pixels (the 4:3 picture area).
    fn to_framebuffer(&self, p: PhysicalPosition<f64>) -> Option<(i16, i16)> {
        let size = self.video.as_ref()?.window.inner_size();
        let (sw, sh) = (size.width as f64, size.height as f64);
        let scale = (sw / W as f64).min(sh / H as f64);
        let (ox, oy) = ((sw - W as f64 * scale) / 2.0, (sh - H as f64 * scale) / 2.0);
        let (x, y) = ((p.x - ox) / scale, (p.y - oy) / scale);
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

        self.input.poll();
        let actions = self.input.take();
        self.shell.update(dt, &actions);
        if self.shell.quit {
            event_loop.exit();
            return;
        }
        if std::mem::take(&mut self.shell.toggle_fullscreen) {
            if let Some(v) = &self.video {
                let fs = v.window.fullscreen().is_some();
                v.window.set_fullscreen(if fs { None } else { Some(Fullscreen::Borderless(None)) });
            }
        }
        self.shell.draw(&mut self.pix);
        let t = (now - self.start).as_secs_f32();
        let signal = self.shell.console.signal;
        if let Some(v) = &mut self.video {
            v.present(self.pix.data(), signal, t);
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
        let window = Arc::new(event_loop.create_window(attrs).expect("create window"));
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

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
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

/// Headless scripted session: boot, navigate, open things; save frames.
fn capture(dir: &str) {
    std::fs::create_dir_all(dir).expect("create capture dir");
    let mut shell = Shell::new(Console::default(), Audio::silent(), fake_hour());
    let mut pix = Pixmap::new(W, H).unwrap();
    use Action::*;
    let script: &[(f32, Option<Action>, Option<&str>)] = &[
        (0.40, None, Some("01_boot_black")),
        (1.30, None, Some("02_boot_logo_fading_in")),
        (3.00, None, Some("03_boot_logo")),
        (7.00, None, Some("04_home_games")),
        (7.50, Some(Down), None),
        (8.20, None, Some("05_home_games_item2")),
        (8.50, Some(Left), None),
        (9.20, None, Some("06_home_music")),
        (9.50, Some(Left), None),
        (10.0, Some(Down), None),
        (10.3, Some(Down), None),
        (10.6, Some(Confirm), None),
        (11.3, None, Some("07_system_information")),
        (11.5, Some(Back), None),
        (12.0, Some(Click(300, 150)), None),
        (12.2, Some(Click(400, 150)), None),
        (12.4, Some(Click(500, 150)), None),
        (13.2, None, Some("08_home_store_clicked")),
        (13.3, Some(Confirm), None),
        (13.8, None, Some("09_store_unavailable")),
        (16.5, Some(HostMenu), None),
        (16.8, None, Some("10_host_menu")),
    ];
    let dt = 1.0 / 60.0;
    let mut t = 0.0;
    let mut next = 0;
    while next < script.len() {
        let mut actions = Vec::new();
        while next < script.len() && script[next].0 <= t {
            let (_, action, shot) = script[next];
            if let Some(a) = action {
                actions.push(a);
            }
            if let Some(name) = shot {
                shell.draw(&mut pix);
                let path = format!("{dir}/{name}.png");
                pix.save_png(&path).expect("save png");
                println!("captured {path}");
            }
            next += 1;
        }
        shell.update(dt, &actions);
        t += dt;
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(i) = args.iter().position(|a| a == "--capture") {
        capture(args.get(i + 1).map(String::as_str).unwrap_or("capture"));
        return;
    }
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("intella-tandem [--windowed] [--capture DIR]");
        return;
    }
    let console = Console::load();
    if Console::path().is_some_and(|p| !p.exists()) {
        console.save();
    }
    let (audio, device) = Audio::open();
    let event_loop = EventLoop::new().expect("event loop");
    let mut app = App {
        windowed: args.iter().any(|a| a == "--windowed"),
        video: None,
        shell: Shell::new(console, audio, fake_hour()),
        input: Input::new(true),
        _audio: device,
        pix: Pixmap::new(W, H).unwrap(),
        start: Instant::now(),
        last: Instant::now(),
        cursor: PhysicalPosition::new(0.0, 0.0),
        cursor_shown_until: None,
        modifiers: ModifiersState::default(),
    };
    event_loop.run_app(&mut app).expect("run");
}
