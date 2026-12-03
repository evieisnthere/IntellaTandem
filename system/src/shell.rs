//! The console's system shell: boot sequence, then the home screen, plus the
//! host menu (which belongs to the simulator on the PC, not to the console).

use tiny_skia::{Pixmap, PixmapPaint, Transform};

use crate::audio::{Audio, Sound, Tone, SCALE};
use crate::config::Console;
use crate::gfx::{self, Align, Rgba, Text, Weight, H, W};
use crate::home::Home;
use crate::input::Action;

/// Boot timeline, matched to branding/boot_chord.wav (chord hits at 0.75 s).
const LOGO_IN: f32 = 0.75;
const LOGO_IN_LEN: f32 = 1.0;
const LOGO_OUT: f32 = 4.7;
const LOGO_OUT_LEN: f32 = 0.6;
const BOOT_END: f32 = 5.45;

enum Scene {
    Boot { t: f32, started: bool },
    Home(Box<Home>),
}

pub struct Shell {
    pub console: Console,
    pub quit: bool,
    pub toggle_fullscreen: bool,
    audio: Audio,
    text: Text,
    scene: Scene,
    logo: Pixmap,
    chord: Option<Sound>,
    host_menu: Option<usize>,
    fake_hour: Option<f32>,
}

const HOST_ITEMS: [&str; 3] = ["Resume", "Toggle fullscreen", "Quit simulator"];

fn smooth(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

impl Shell {
    pub fn new(console: Console, audio: Audio, fake_hour: Option<f32>) -> Shell {
        let svg = include_bytes!("../../branding/boot_screen.svg");
        let mut logo = Pixmap::new(W, H).expect("pixmap");
        if let Ok(tree) = resvg::usvg::Tree::from_data(svg, &resvg::usvg::Options::default()) {
            resvg::render(&tree, Transform::identity(), &mut logo.as_mut());
        }
        let chord = Sound::from_wav(include_bytes!("../../branding/boot_chord.wav"));
        Shell {
            console,
            quit: false,
            toggle_fullscreen: false,
            audio,
            text: Text::new(),
            scene: Scene::Boot { t: 0.0, started: false },
            logo,
            chord,
            host_menu: None,
            fake_hour,
        }
    }

    pub fn update(&mut self, dt: f32, actions: &[Action]) {
        // The host menu sits above everything and pauses the console UI.
        let mut console_actions = Vec::new();
        for &a in actions {
            if a == Action::HostMenu {
                self.host_menu = if self.host_menu.is_some() { None } else { Some(0) };
                continue;
            }
            let a = match (a, self.host_menu) {
                // Clicking a host menu row selects and confirms it.
                (Action::Click(_, y), Some(_)) => {
                    let row = ((y as f32 - 24.0 - 54.0 + 17.0) / 26.0).floor();
                    if row >= 0.0 && (row as usize) < HOST_ITEMS.len() {
                        self.host_menu = Some(row as usize);
                        Action::Confirm
                    } else {
                        Action::Back
                    }
                }
                _ => a,
            };
            match &mut self.host_menu {
                Some(sel) => match a {
                    Action::Up => *sel = sel.saturating_sub(1),
                    Action::Down => *sel = (*sel + 1).min(HOST_ITEMS.len() - 1),
                    Action::Back => self.host_menu = None,
                    Action::Confirm => {
                        match *sel {
                            0 => {}
                            1 => self.toggle_fullscreen = true,
                            _ => self.quit = true,
                        }
                        self.host_menu = None;
                    }
                    _ => {}
                },
                None => console_actions.push(a),
            }
        }

        match &mut self.scene {
            Scene::Boot { t, started } => {
                if !*started {
                    *started = true;
                    if let Some(c) = &self.chord {
                        self.audio.play(c, 0.85);
                    }
                }
                // The boot sequence cannot be skipped: input is ignored.
                *t += dt;
                if *t >= BOOT_END {
                    self.scene = Scene::Home(Box::new(Home::new(&self.console, self.fake_hour, &mut self.text)));
                    // a quiet landing note as the home screen appears
                    self.audio.note(SCALE[5], 0.06, Tone::Tick);
                }
            }
            Scene::Home(home) => {
                if self.host_menu.is_none() {
                    home.update(dt, &console_actions, &self.audio);
                }
            }
        }
    }

    pub fn draw(&mut self, pix: &mut Pixmap) {
        match &self.scene {
            Scene::Boot { t, .. } => {
                pix.fill(tiny_skia::Color::BLACK);
                let o = smooth((t - LOGO_IN) / LOGO_IN_LEN) * (1.0 - smooth((t - LOGO_OUT) / LOGO_OUT_LEN));
                if o > 0.0 {
                    let paint = PixmapPaint { opacity: o, ..Default::default() };
                    pix.draw_pixmap(0, 0, self.logo.as_ref(), &paint, Transform::identity(), None);
                }
            }
            Scene::Home(home) => home.draw(pix, &mut self.text),
        }
        if let Some(sel) = self.host_menu {
            self.draw_host_menu(pix, sel);
        }
    }

    /// Deliberately plain and utilitarian, so it never reads as part of the console.
    fn draw_host_menu(&mut self, pix: &mut Pixmap, sel: usize) {
        gfx::fill_rect(pix, 0.0, 0.0, W as f32, H as f32, Rgba(0, 0, 0, 150));
        let (x, y, w, h) = (24.0, 24.0, 300.0, 64.0 + HOST_ITEMS.len() as f32 * 26.0);
        gfx::fill_rect(pix, x, y, w, h, Rgba(28, 28, 28, 245));
        gfx::fill_rect(pix, x, y, w, 26.0, Rgba(200, 160, 40, 255));
        let t = &mut self.text;
        t.draw(pix, Weight::SemiBold, "HOST  ·  Tandem simulator", 12.0, x + 10.0, y + 17.5, Rgba(20, 20, 20, 255), Align::Left);
        for (i, item) in HOST_ITEMS.iter().enumerate() {
            let iy = y + 54.0 + i as f32 * 26.0;
            if i == sel {
                gfx::fill_rect(pix, x + 6.0, iy - 17.0, w - 12.0, 24.0, Rgba(70, 70, 70, 255));
            }
            t.draw(pix, Weight::Regular, item, 13.0, x + 14.0, iy, Rgba(235, 235, 235, 255), Align::Left);
        }
        t.draw(pix, Weight::Regular, "F10 to close", 11.0, x + 14.0, y + h - 10.0, Rgba(150, 150, 150, 255), Align::Left);
    }
}
