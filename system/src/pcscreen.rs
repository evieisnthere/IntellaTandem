//! The PC Library: the computer's own games as a shelf of capsules (Steam's
//! portrait art where there is some), launched with the controller. While a
//! game runs the console steps aside, quiet and ignoring the pad, and shows
//! what's playing; when the game closes it takes the screen back.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use tiny_skia::{FillRule, FilterQuality, Mask, Pixmap, PixmapPaint, Transform};

use crate::audio::Audio;
use crate::cdscreen::{fit, mmss, VFD};
use crate::gfx::{self, fill_rounded, Align, Rgba, Text, Weight};
use crate::input::Action;
use crate::pcgames::{self, Kind, PcGame, Session, State};
use crate::ui::{self, smooth};

enum Art {
    /// A portrait capsule, cropped to fill.
    Capsule(Pixmap),
    /// A small square icon (Minecraft instances), shown on a made-up capsule.
    Icon(Pixmap),
}

type ArtCache = HashMap<PathBuf, Option<Arc<Art>>>;
static ART: Mutex<Option<ArtCache>> = Mutex::new(None);

fn art_of(p: &Option<PathBuf>) -> Option<Arc<Art>> {
    let p = p.as_ref()?;
    ART.lock().unwrap().as_ref()?.get(p).cloned().flatten()
}

fn load_art(p: &PathBuf) -> Option<Art> {
    let img = image::open(p).ok()?;
    let portrait = img.height() as f32 > img.width() as f32 * 1.2;
    let big = img.width() >= 180;
    let (w, h) = if portrait || big { (192, 288) } else { (96, 96) };
    let img = if portrait || big { img.resize_to_fill(w, h, image::imageops::FilterType::Triangle) } else { img.resize(w, h, image::imageops::FilterType::Nearest) };
    let img = img.to_rgba8();
    let mut pix = Pixmap::new(img.width(), img.height())?;
    for (d, s) in pix.pixels_mut().iter_mut().zip(img.pixels()) {
        *d = tiny_skia::ColorU8::from_rgba(s[0], s[1], s[2], s[3]).premultiply();
    }
    Some(if portrait || big { Art::Capsule(pix) } else { Art::Icon(pix) })
}

const COLS: usize = 5;
const CW: f32 = 96.0;
const CH: f32 = 144.0;
const GAP_X: f32 = 20.0;
const PITCH_Y: f32 = 184.0;
const X0: f32 = 40.0;
const Y0: f32 = 116.0;

/// Where a PC game is up to, as the console sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Off,
    /// Asked to start; the console still shows "Starting…".
    Starting,
    /// It has the screen.
    Running,
}

pub struct PcScreen {
    incoming: Arc<Mutex<Option<Vec<PcGame>>>>,
    games: Vec<PcGame>,
    ready: bool,
    sel: usize,
    scroll: f32,
    appear: f32,
    pub closed: bool,
    session: Option<Session>,
    /// Set when the game's phase changes: the console steps aside for it.
    pub phase_changed: Option<Phase>,
    phase: Phase,
    message: Option<(String, f32)>,
    time: f32,
}

impl PcScreen {
    pub fn new() -> PcScreen {
        let incoming = Arc::new(Mutex::new(None));
        let out = incoming.clone();
        std::thread::Builder::new()
            .name("pc-library".into())
            .spawn(move || {
                let games = pcgames::scan();
                *out.lock().unwrap() = Some(games.clone());
                for g in games {
                    let Some(p) = g.art else { continue };
                    if ART.lock().unwrap().get_or_insert_with(Default::default).contains_key(&p) {
                        continue;
                    }
                    let a = load_art(&p).map(Arc::new);
                    ART.lock().unwrap().get_or_insert_with(Default::default).insert(p, a);
                }
            })
            .expect("pc library thread");
        PcScreen { incoming, games: Vec::new(), ready: false, sel: 0, scroll: 0.0, appear: 0.0, closed: false, session: None, phase_changed: None, phase: Phase::Off, message: None, time: 0.0 }
    }

    /// True while a PC game is starting or has the screen.
    pub fn playing(&self) -> bool {
        self.phase != Phase::Off
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    fn set_phase(&mut self, p: Phase) {
        if p != self.phase {
            self.phase = p;
            self.phase_changed = Some(p);
        }
    }

    /// Quit Game from the quick menu.
    pub fn stop_game(&mut self) {
        if let Some(s) = &mut self.session {
            s.stop();
            let t = mmss(s.seconds());
            self.message = Some((format!("Game closed · played {t}"), 3.0));
        }
        self.session = None;
        self.set_phase(Phase::Off);
    }

    pub fn tick(&mut self, dt: f32) {
        self.time += dt;
        self.appear = (self.appear + dt / 0.25).min(1.0);
        if !self.ready {
            if let Some(g) = self.incoming.lock().unwrap().take() {
                self.games = g;
                self.ready = true;
            }
        }
        if let Some((_, t)) = &mut self.message {
            *t -= dt;
            if *t <= 0.0 {
                self.message = None;
            }
        }
        let row = (self.sel / COLS) as f32;
        let target = (row * PITCH_Y + CH + 40.0 - 314.0).max(0.0);
        self.scroll += (target - self.scroll) * (1.0 - (-dt * 12.0).exp());
        if let Some(s) = &mut self.session {
            let st = s.poll();
            let phase = match st {
                State::Starting => Phase::Starting,
                State::Running => Phase::Running,
                _ => Phase::Off,
            };
            let s_state = st;
            self.set_phase(phase);
            let Some(s) = &mut self.session else { return };
            match s_state {
                State::Ended => {
                    let t = mmss(s.seconds());
                    self.message = Some((format!("Welcome back · played {t}"), 3.0));
                    self.session = None;
                }
                State::Failed => {
                    self.message = Some((format!("{} didn't start", fit(&s.game.title, 28)), 4.0));
                    self.session = None;
                }
                _ => {}
            }
        }
    }

    pub fn handle(&mut self, a: Action, audio: &Audio) {
        if let Some(s) = &self.session {
            // the game has the controller; only waiting for one to start can be cancelled
            if s.state == State::Starting && a == Action::Back {
                ui::close_sound(audio);
                self.session = None;
                self.set_phase(Phase::Off);
            }
            return;
        }
        let n = self.games.len();
        match a {
            Action::Back => {
                ui::close_sound(audio);
                self.closed = true;
            }
            Action::Left | Action::Right | Action::Up | Action::Down if n > 0 => {
                let s = self.sel as isize;
                let next = match a {
                    Action::Left if s % COLS as isize > 0 => s - 1,
                    Action::Right if s % (COLS as isize) < COLS as isize - 1 => s + 1,
                    Action::Up => s - COLS as isize,
                    Action::Down => {
                        let (t, last) = (s + COLS as isize, n as isize - 1);
                        if t <= last { t } else if last / COLS as isize > s / COLS as isize { last } else { s }
                    }
                    _ => s,
                };
                if next >= 0 && (next as usize) < n && next != s {
                    self.sel = next as usize;
                    ui::tick(audio, self.sel);
                } else {
                    ui::thud(audio);
                }
            }
            Action::Confirm => {
                let Some(g) = self.games.get(self.sel) else {
                    ui::thud(audio);
                    return;
                };
                match Session::launch(g) {
                    Ok(s) => {
                        ui::confirm_sound(audio);
                        self.session = Some(s);
                        self.set_phase(Phase::Starting);
                    }
                    Err(e) => {
                        ui::thud(audio);
                        self.message = Some((e, 4.0));
                    }
                }
            }
            _ => {}
        }
    }

    pub fn draw(&self, pix: &mut Pixmap, text: &mut Text) {
        let a = smooth(self.appear);
        gfx::darken(pix, 1.0 - 0.5 * a);
        if let Some(s) = &self.session {
            self.draw_playing(pix, text, s, a);
            return;
        }
        if self.ready && self.games.is_empty() {
            let lines = [
                "No games found on this computer yet.",
                "",
                "Installed Steam games show up here, with non-Steam games added to Steam,",
                "Minecraft instances from Prism Launcher and the Modrinth App,",
                "and anything you list in pcgames.toml beside the console's settings.",
            ];
            for (i, l) in lines.iter().enumerate() {
                text.draw(pix, Weight::Regular, l, 13.0, X0, 150.0 + i as f32 * 22.0, Rgba::WHITE.alpha(0.7 * a), Align::Left);
            }
        }

        for (i, g) in self.games.iter().enumerate() {
            let (c, r) = (i % COLS, i / COLS);
            let x = X0 + c as f32 * (CW + GAP_X);
            let y = Y0 + r as f32 * PITCH_Y - self.scroll;
            if y + CH + 30.0 < 100.0 || y > 430.0 {
                continue;
            }
            let f = i == self.sel;
            let grow = if f { 6.0 } else { 0.0 };
            self.draw_capsule(pix, text, g, x - grow / 2.0, y - grow, CW + grow, CH + grow * 1.5, a);
            if f {
                if let Some(p) = gfx::rounded_rect(x - grow / 2.0 - 2.0, y - grow - 2.0, CW + grow + 4.0, CH + grow * 1.5 + 4.0, 5.0) {
                    let pulse = 0.65 + 0.35 * (self.time * 3.5).sin().abs();
                    gfx::stroke_path(pix, &p, VFD.alpha(pulse * a), 2.0);
                }
            }
            let ty = y + CH + 22.0;
            if ty < 432.0 && ty > 100.0 {
                text.draw_shadowed(pix, if f { Weight::SemiBold } else { Weight::Regular }, &fit(&g.title, 15), 11.5, x + CW / 2.0, ty, Rgba::WHITE.alpha(a * if f { 1.0 } else { 0.7 }), Align::Center);
                if f {
                    text.draw(pix, Weight::Regular, g.kind.name(), 9.5, x + CW / 2.0, ty + 14.0, VFD.alpha(0.9 * a), Align::Center);
                }
            }
        }
        // the header sits over the scrolled rows
        for i in 0..26 {
            let t = i as f32 / 26.0;
            gfx::fill_rect(pix, 0.0, i as f32 * 4.0, 640.0, 4.0, Rgba(6, 8, 16, 255).alpha(a * (0.97 - 0.6 * t * t)));
        }
        text.draw_shadowed(pix, Weight::SemiBold, "PC Library", 24.0, X0, 64.0, Rgba::WHITE.alpha(a), Align::Left);
        let sub = if !self.ready {
            "Looking for games on this computer…".to_string()
        } else {
            let mut kinds: Vec<&str> = Vec::new();
            for g in &self.games {
                let k = if g.kind.minecraft() { "Minecraft" } else if g.kind == Kind::Custom { "your own" } else { "Steam" };
                if !kinds.contains(&k) {
                    kinds.push(k);
                }
            }
            format!("{} game{} on this computer{}{}", self.games.len(), if self.games.len() == 1 { "" } else { "s" }, if kinds.is_empty() { "" } else { " · " }, kinds.join(", "))
        };
        text.draw_shadowed(pix, Weight::Regular, &sub, 13.0, X0, 86.0, Rgba::WHITE.alpha(0.65 * a), Align::Left);

        ui::hints_at(pix, text, &[("I", "Play"), ("II", "Back")], a);
        self.draw_message(pix, text, a);
    }

    fn draw_message(&self, pix: &mut Pixmap, text: &mut Text, a: f32) {
        if let Some((msg, t)) = &self.message {
            let k = (t / 0.3).min(1.0) * a;
            let w = text.measure(Weight::Regular, msg, 13.0) + 36.0;
            fill_rounded(pix, (640.0 - w) / 2.0, 392.0, w, 32.0, 16.0, Rgba(10, 12, 20, 220).alpha(k));
            text.draw(pix, Weight::Regular, msg, 13.0, 320.0, 413.0, Rgba::WHITE.alpha(k), Align::Center);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_capsule(&self, pix: &mut Pixmap, text: &mut Text, g: &PcGame, x: f32, y: f32, w: f32, h: f32, a: f32) {
        fill_rounded(pix, x + 4.0, y + 6.0, w, h, 4.0, Rgba(0, 0, 0, 120).alpha(a));
        let mut m = Mask::new(pix.width(), pix.height());
        if let (Some(mm), Some(p)) = (m.as_mut(), gfx::rounded_rect(x, y, w, h, 4.0)) {
            mm.fill_path(&p, FillRule::Winding, true, Transform::identity());
        }
        let paint = PixmapPaint { opacity: a, quality: FilterQuality::Bilinear, ..Default::default() };
        match art_of(&g.art).as_deref() {
            Some(Art::Capsule(p)) => {
                let s = (w / p.width() as f32).max(h / p.height() as f32);
                let t = Transform::from_scale(s, s).post_translate(x + (w - p.width() as f32 * s) / 2.0, y + (h - p.height() as f32 * s) / 2.0);
                pix.draw_pixmap(0, 0, p.as_ref(), &paint, t, m.as_ref());
            }
            other => {
                self.made_capsule(pix, text, g, x, y, w, h, a, m.as_ref());
                if let Some(Art::Icon(p)) = other {
                    let s = (w * 0.6) / p.width() as f32;
                    let t = Transform::from_scale(s, s).post_translate(x + w * 0.2, y + h * 0.18);
                    let paint = PixmapPaint { opacity: a, quality: FilterQuality::Nearest, ..Default::default() };
                    pix.draw_pixmap(0, 0, p.as_ref(), &paint, t, m.as_ref());
                }
            }
        }
        if let Some(p) = gfx::rounded_rect(x, y, w, h, 4.0) {
            gfx::stroke_path(pix, &p, Rgba::WHITE.alpha(0.18 * a), 1.0);
        }
    }

    /// A capsule for a game with no art: Minecraft gets its blocks, others
    /// a colour from their name.
    #[allow(clippy::too_many_arguments)]
    fn made_capsule(&self, pix: &mut Pixmap, text: &mut Text, g: &PcGame, x: f32, y: f32, w: f32, h: f32, a: f32, m: Option<&Mask>) {
        let mut cap = Pixmap::new(w.ceil() as u32, h.ceil() as u32).unwrap();
        if g.kind.minecraft() {
            // a grass block, in big pixels
            let px = w / 8.0;
            let mut seed = g.title.bytes().fold(7u32, |h, b| h.wrapping_mul(31).wrapping_add(b as u32));
            for j in 0..((h / px).ceil() as u32) {
                for i in 0..8 {
                    seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
                    let v = ((seed >> 16) % 24) as u8;
                    let top = j < 3 || (j == 3 && seed % 3 == 0);
                    let c = if top { Rgba(70 + v, 140 + v, 50 + v / 2, 255) } else { Rgba(120 + v, 84 + v / 2, 56 + v / 3, 255) };
                    gfx::fill_rect(&mut cap, i as f32 * px, j as f32 * px, px + 0.5, px + 0.5, c);
                }
            }
            gfx::fill_rect(&mut cap, 0.0, h - 44.0, w, 44.0, Rgba(0, 0, 0, 150));
        } else {
            let hsh = g.title.bytes().fold(2166136261u32, |h, b| (h ^ b as u32).wrapping_mul(16777619));
            let base = [Rgba(40, 70, 130, 255), Rgba(120, 50, 70, 255), Rgba(40, 110, 100, 255), Rgba(110, 80, 40, 255), Rgba(80, 50, 120, 255)][hsh as usize % 5];
            for i in 0..12 {
                let t = i as f32 / 12.0;
                let k = 1.1 - 0.6 * t;
                let c = Rgba((base.0 as f32 * k) as u8, (base.1 as f32 * k) as u8, (base.2 as f32 * k) as u8, 255);
                gfx::fill_rect(&mut cap, 0.0, h * t, w, h / 12.0 + 1.0, c);
            }
        }
        // title along the bottom
        let words: Vec<&str> = g.title.split_whitespace().collect();
        let mut lines: Vec<String> = Vec::new();
        let mut cur = String::new();
        for wd in words {
            let next = if cur.is_empty() { wd.to_string() } else { format!("{cur} {wd}") };
            if text.measure(Weight::SemiBold, &next, 12.0) > w - 12.0 && !cur.is_empty() {
                lines.push(std::mem::take(&mut cur));
                cur = wd.to_string();
            } else {
                cur = next;
            }
        }
        lines.push(cur);
        let lines: Vec<String> = lines.into_iter().rev().take(3).collect::<Vec<_>>().into_iter().rev().collect();
        for (i, l) in lines.iter().enumerate() {
            let ly = h - 10.0 - (lines.len() - 1 - i) as f32 * 14.0;
            text.draw(&mut cap, Weight::SemiBold, &fit(l, 16), 12.0, 6.0, ly, Rgba::WHITE, Align::Left);
        }
        let paint = PixmapPaint { opacity: a, quality: FilterQuality::Nearest, ..Default::default() };
        pix.draw_pixmap(0, 0, cap.as_ref(), &paint, Transform::from_translate(x, y), m);
    }

    fn draw_playing(&self, pix: &mut Pixmap, text: &mut Text, s: &Session, a: f32) {
        gfx::darken(pix, 0.35);
        let (x, y, w, h) = (64.0, 104.0, 168.0, 252.0);
        self.draw_capsule(pix, text, &s.game, x, y, w, h, a);
        let tx = 268.0;
        text.draw(pix, Weight::SemiBold, &s.game.kind.name().to_uppercase(), 10.0, tx, 140.0, VFD.alpha(a), Align::Left);
        text.draw_shadowed(pix, Weight::SemiBold, &fit(&s.game.title, 26), 22.0, tx, 168.0, Rgba::WHITE.alpha(a), Align::Left);
        let (state, lines): (String, &[&str]) = match s.state {
            State::Starting => {
                let dots = ".".repeat(1 + (self.time * 2.5) as usize % 3);
                (
                    format!("Starting{dots}"),
                    if matches!(s.game.kind, Kind::Steam | Kind::SteamShortcut) {
                        &["Steam is starting the game. It may update", "it first, or ask you something on the desktop."]
                    } else if s.game.kind.minecraft() {
                        &["The launcher is starting Minecraft."]
                    } else {
                        &[""]
                    },
                )
            }
            _ => (
                format!("Now playing · {}", mmss(s.seconds())),
                &["The console steps aside while you play,", "and comes back when the game closes."],
            ),
        };
        text.draw_shadowed(pix, Weight::Regular, &state, 15.0, tx, 204.0, Rgba::WHITE.alpha(0.9 * a), Align::Left);
        for (i, l) in lines.iter().enumerate() {
            text.draw(pix, Weight::Regular, l, 12.0, tx, 236.0 + i as f32 * 18.0, Rgba::WHITE.alpha(0.6 * a), Align::Left);
        }
        // a slow VFD-style activity bar
        let bx = tx;
        for i in 0..16 {
            let lit = ((self.time * 6.0) as usize % 20).abs_diff(i) < 2;
            fill_rounded(pix, bx + i as f32 * 14.0, 300.0, 10.0, 4.0, 1.0, VFD.alpha(if lit { 0.95 } else { 0.18 } * a));
        }
        if s.state == State::Starting {
            ui::hints_at(pix, text, &[("II", "Stop waiting")], a);
        }
    }
}
