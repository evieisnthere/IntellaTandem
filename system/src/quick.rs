//! The quick menu: Home key or the guide button, from anywhere in the shell.
//! Switch profile, read recent notifications, open Bay A's tray and insert
//! a disc from the shelf, start the screensaver, restart or power off.

use tiny_skia::{Color, GradientStop, LinearGradient, Paint, Pixmap, Point, Rect, SpreadMode, Transform};

use crate::art::{self, Art};
use crate::audio::Audio;
use crate::drive::{Drive, Tray};
use crate::gfx::{self, Align, Rgba, Text, Weight, H, W};
use crate::input::Action;
use crate::profiles::Profile;
use crate::ui::{self, smooth};

pub enum QuickEvent {
    Close,
    SignIn(Profile),
    Screensaver,
    Restart,
    PowerOff,
    QuitGame,
    Tray(Tray),
}

enum Level {
    Main,
    Profiles(Vec<Profile>, Vec<Art>),
    Notes(Vec<String>),
    /// Bay A: (label, detail, what the tray does).
    Shelf(Vec<(String, String, Tray)>),
}

pub struct Quick {
    in_game: bool,
    level: Level,
    sel: usize,
    appear: f32,
    pub closing: bool,
    header: Option<(String, Art)>,
}

const MAIN: [&str; 7] = ["Quit Game", "Bay A", "Switch Profile", "Notifications", "Screensaver", "Restart", "Power Off"];
const PANEL_W: f32 = 250.0;

impl Quick {
    pub fn new(profile: Option<&Profile>, in_game: bool) -> Quick {
        Quick {
            in_game,
            level: Level::Main,
            sel: 0,
            appear: 0.0,
            closing: false,
            header: profile.map(|p| (p.name.clone(), art::avatar(p.avatar, p.colour_rgb()))),
        }
    }

    fn main(&self) -> &'static [&'static str] {
        if self.in_game { &MAIN } else { &MAIN[1..] }
    }

    /// Fully closed after the closing animation.
    pub fn gone(&self) -> bool {
        self.closing && self.appear <= 0.0
    }

    pub fn tick(&mut self, dt: f32) {
        if self.closing {
            self.appear = (self.appear - dt / 0.16).max(0.0);
        } else {
            self.appear = (self.appear + dt / 0.2).min(1.0);
        }
    }

    fn count(&self) -> usize {
        match &self.level {
            Level::Main => self.main().len(),
            Level::Profiles(p, _) => p.len(),
            Level::Notes(_) => 0,
            Level::Shelf(l) => l.len(),
        }
    }

    fn row_y(i: usize) -> f32 {
        150.0 + i as f32 * 34.0
    }

    pub fn handle(&mut self, a: Action, audio: &Audio, history: &[String], drive: &Drive) -> Option<QuickEvent> {
        if self.closing {
            return None;
        }
        let a = match a {
            Action::Click(x, y) => {
                if (x as f32) < W as f32 - PANEL_W {
                    Action::Home
                } else {
                    let i = ((y as f32 - Self::row_y(0) + 22.0) / 34.0).floor();
                    if i < 0.0 || i as usize >= self.count() {
                        return None;
                    }
                    self.sel = i as usize;
                    Action::Confirm
                }
            }
            a => a,
        };
        match a {
            Action::Up | Action::Down => {
                let n = self.count();
                let next = if a == Action::Up { self.sel.checked_sub(1) } else { Some(self.sel + 1) };
                match next.filter(|&s| s < n) {
                    Some(s) => {
                        self.sel = s;
                        ui::tick(audio, s);
                    }
                    None => ui::thud(audio),
                }
            }
            Action::Home => {
                ui::close_sound(audio);
                self.closing = true;
                return Some(QuickEvent::Close);
            }
            Action::Back => {
                ui::close_sound(audio);
                if matches!(self.level, Level::Main) {
                    self.closing = true;
                    return Some(QuickEvent::Close);
                }
                self.sel = match self.level {
                    Level::Shelf(_) => 0,
                    Level::Profiles(..) => 1,
                    _ => 2,
                } + self.in_game as usize;
                self.level = Level::Main;
            }
            Action::Confirm => {
                match &self.level {
                    Level::Main => match self.sel + if self.in_game { 0 } else { 1 } {
                        0 => {
                            self.closing = true;
                            return Some(QuickEvent::QuitGame);
                        }
                        1 => {
                            let tray = drive.tray();
                            let mut rows = Vec::new();
                            if tray != Tray::Open {
                                rows.push(("Open the tray".to_string(), "Take the disc out".to_string(), Tray::Open));
                            }
                            for d in drive.shelf() {
                                let here = tray == Tray::Disc(d.path.clone());
                                let detail = if here { format!("{} · in Bay A", d.kind) } else { d.kind };
                                rows.push((d.label, detail, Tray::Disc(d.path)));
                            }
                            if drive.has_real() && tray != Tray::Auto {
                                rows.push(("Use the disc drive".to_string(), "Swap discs by hand".to_string(), Tray::Auto));
                            }
                            self.level = Level::Shelf(rows);
                            self.sel = 0;
                            ui::open_sound(audio);
                        }
                        2 => {
                            let list = Profile::list();
                            if list.is_empty() {
                                ui::thud(audio);
                                return None;
                            }
                            let arts = list.iter().map(|p| art::avatar(p.avatar, p.colour_rgb())).collect();
                            self.level = Level::Profiles(list, arts);
                            self.sel = 0;
                            ui::open_sound(audio);
                        }
                        3 => {
                            self.level = Level::Notes(history.to_vec());
                            ui::open_sound(audio);
                        }
                        4 => {
                            self.closing = true;
                            return Some(QuickEvent::Screensaver);
                        }
                        5 => {
                            self.closing = true;
                            return Some(QuickEvent::Restart);
                        }
                        _ => {
                            self.closing = true;
                            return Some(QuickEvent::PowerOff);
                        }
                    },
                    Level::Profiles(list, _) => {
                        let p = list[self.sel].clone();
                        ui::confirm_sound(audio);
                        self.closing = true;
                        return Some(QuickEvent::SignIn(p));
                    }
                    Level::Notes(_) => {}
                    Level::Shelf(rows) => {
                        let Some(row) = rows.get(self.sel) else { return None };
                        ui::confirm_sound(audio);
                        self.closing = true;
                        return Some(QuickEvent::Tray(row.2.clone()));
                    }
                }
            }
            _ => {}
        }
        None
    }

    pub fn draw(&self, pix: &mut Pixmap, text: &mut Text) {
        let a = smooth(self.appear);
        if a <= 0.0 {
            return;
        }
        gfx::darken(pix, 1.0 - 0.35 * a);
        let x = W as f32 - PANEL_W * a;
        let c = |al: f32| Color::from_rgba(0.02, 0.03, 0.06, al).unwrap();
        if let Some(shader) = LinearGradient::new(
            Point::from_xy(x, 0.0),
            Point::from_xy(x + PANEL_W, 0.0),
            vec![GradientStop::new(0.0, c(0.55)), GradientStop::new(0.25, c(0.86)), GradientStop::new(1.0, c(0.92))],
            SpreadMode::Pad,
            Transform::identity(),
        ) {
            let paint = Paint { shader, ..Default::default() };
            pix.fill_rect(Rect::from_xywh(x, 0.0, PANEL_W, H as f32).unwrap(), &paint, Transform::identity(), None);
        }
        gfx::line(pix, x + 0.5, 0.0, x + 0.5, H as f32, Rgba::WHITE.alpha(0.12 * a), 1.0);
        let lx = x + 28.0;
        match &self.header {
            Some((name, av)) => {
                art::draw_tile(pix, av, lx - 6.0, 44.0, 48.0, 48.0, a, 0.5);
                text.draw(pix, Weight::SemiBold, name, 17.0, lx + 50.0, 68.0, Rgba::WHITE.alpha(a), Align::Left);
                text.draw(pix, Weight::Regular, "Signed in", 12.0, lx + 50.0, 86.0, Rgba::WHITE.alpha(0.6 * a), Align::Left);
            }
            None => {
                text.draw(pix, Weight::SemiBold, "Not signed in", 17.0, lx, 72.0, Rgba::WHITE.alpha(a), Align::Left);
            }
        }
        let heading = match &self.level {
            Level::Main => "Quick Menu",
            Level::Profiles(..) => "Switch Profile",
            Level::Notes(_) => "Notifications",
            Level::Shelf(_) => "Bay A",
        };
        text.draw(pix, Weight::Medium, heading, 12.0, lx, 122.0, Rgba(160, 190, 240, 255).alpha(a), Align::Left);
        match &self.level {
            Level::Main => {
                for (i, label) in self.main().iter().enumerate() {
                    self.row(pix, text, i, label, None, lx, a);
                }
            }
            Level::Profiles(list, arts) => {
                for (i, p) in list.iter().enumerate() {
                    self.row(pix, text, i, &p.name, Some(&arts[i]), lx, a);
                }
            }
            Level::Shelf(rows) => {
                if rows.len() <= 1 {
                    text.draw(pix, Weight::Regular, "Put disc folders or .iso images in", 11.0, lx, Self::row_y(rows.len()) + 4.0, Rgba::WHITE.alpha(0.55 * a), Align::Left);
                    text.draw(pix, Weight::Regular, "the shelf folder to insert them here", 11.0, lx, Self::row_y(rows.len()) + 18.0, Rgba::WHITE.alpha(0.55 * a), Align::Left);
                }
                for (i, (label, detail, _)) in rows.iter().take(9).enumerate() {
                    let short: String = label.chars().take(24).collect();
                    self.row(pix, text, i, &short, None, lx, a);
                    text.draw(pix, Weight::Regular, detail, 10.0, lx + 2.0, Self::row_y(i) + 13.0, Rgba::WHITE.alpha(0.45 * a), Align::Left);
                }
            }
            Level::Notes(notes) => {
                if notes.is_empty() {
                    text.draw(pix, Weight::Regular, "No notifications", 14.0, lx, Self::row_y(0), Rgba::WHITE.alpha(0.6 * a), Align::Left);
                }
                for (i, n) in notes.iter().take(8).enumerate() {
                    text.draw(pix, Weight::Regular, n, 13.0, lx, Self::row_y(0) + i as f32 * 26.0, Rgba::WHITE.alpha(0.8 * a), Align::Left);
                }
            }
        }
        let hints: &[(&str, &str)] = if matches!(self.level, Level::Notes(_)) { &[("II", "Back")] } else { &[("I", "Select"), ("II", "Back")] };
        ui::hints_at(pix, text, hints, a);
    }

    #[allow(clippy::too_many_arguments)]
    fn row(&self, pix: &mut Pixmap, text: &mut Text, i: usize, label: &str, icon: Option<&Art>, lx: f32, a: f32) {
        let y = Self::row_y(i);
        let f = i == self.sel;
        if f {
            ui::band(pix, lx - 16.0, y - 22.0, PANEL_W - 24.0, 32.0, a);
        }
        let mut tx = lx;
        if let Some(icon) = icon {
            art::draw_tile(pix, icon, lx - 4.0, y - 21.0, 28.0, 28.0, a, 0.0);
            tx += 32.0;
        }
        text.draw(pix, if f { Weight::SemiBold } else { Weight::Regular }, label, 15.0, tx, y,
                  Rgba::WHITE.alpha(a * if f { 1.0 } else { 0.7 }), Align::Left);
    }
}
