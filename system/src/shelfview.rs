//! The disc shelf: a bookcase of the discs in your library, over whatever
//! is on screen. Games, music and video sit on their own shelves as spines;
//! the one you pick slides out and turns to show its cover, and inserting it
//! takes the disc out of its case and onto Bay A's tray, which closes and
//! starts reading. Button III ejects the disc that's in.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use tiny_skia::{FillRule, FilterQuality, Mask, Pixmap, PixmapPaint, Transform};

use crate::audio::Audio;
use crate::cdscreen::{fit, VFD};
use crate::drive::{self, DiscClass, Drive, ShelfDisc, Tray};
use crate::gfx::{self, fill_rounded, Align, Rgba, Text, Weight};
use crate::input::Action;
use crate::ui::{self, smooth};

pub enum ShelfEvent {
    Close,
    Tray(Tray),
}

/// Covers already loaded, kept between visits to the shelf.
type CoverCache = HashMap<PathBuf, Option<Arc<Pixmap>>>;
static COVERS: Mutex<Option<CoverCache>> = Mutex::new(None);

fn cover_of(p: &PathBuf) -> Option<Arc<Pixmap>> {
    COVERS.lock().unwrap().as_ref().and_then(|c| c.get(p).cloned()).flatten()
}

const NAMES: [&str; 3] = ["GAMES", "MUSIC", "VIDEO"];
const EMPTY: [&str; 3] = ["No game discs", "No music discs", "No video discs"];

// The bookcase.
const X0: f32 = 262.0;
const X1: f32 = 618.0;
const BOARD: [f32; 3] = [172.0, 288.0, 404.0];
const BOARD_H: f32 = 9.0;
const GAP: f32 = 2.0;

// The left column: the case in your hands, and the console below it.
const CX: f32 = 132.0;
const CY: f32 = 178.0;
const SLAB_Y: f32 = 354.0;
const SLOT_X: f32 = 44.0;
const SLOT_W: f32 = 120.0;
const TRAY_DEPTH: f32 = 58.0;

/// Spine thickness and height on the shelf.
fn spine(c: DiscClass) -> (f32, f32) {
    match c {
        DiscClass::Game => (26.0, 106.0),
        DiscClass::Audio => (17.0, 92.0),
        DiscClass::Video => (22.0, 110.0),
        DiscClass::Data => (18.0, 96.0),
    }
}

/// The case in your hands: width, height.
fn case(c: DiscClass) -> (f32, f32) {
    match c {
        DiscClass::Game => (148.0, 186.0),
        DiscClass::Audio => (168.0, 150.0),
        DiscClass::Video => (134.0, 190.0),
        DiscClass::Data => (150.0, 150.0),
    }
}

fn row_of(c: DiscClass) -> usize {
    match c {
        DiscClass::Game | DiscClass::Data => 0,
        DiscClass::Audio => 1,
        DiscClass::Video => 2,
    }
}

/// A steady colour for a disc with no art: from its name.
fn name_colour(s: &str) -> Rgba {
    let h = s.bytes().fold(2166136261u32, |h, b| (h ^ b as u32).wrapping_mul(16777619));
    let hue = (h % 360) as f32 / 60.0;
    let (s, v) = (0.55, 0.62);
    let c = v * s;
    let x = c * (1.0 - (hue % 2.0 - 1.0).abs());
    let (r, g, b) = match hue as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = v - c;
    Rgba(((r + m) * 255.0) as u8, ((g + m) * 255.0) as u8, ((b + m) * 255.0) as u8, 255)
}

/// The average colour of a cover, a little deepened for a spine.
fn cover_colour(p: &Pixmap) -> Rgba {
    let (mut r, mut g, mut b, mut n) = (0u32, 0u32, 0u32, 0u32);
    for px in p.pixels().iter().step_by(37) {
        r += px.red() as u32;
        g += px.green() as u32;
        b += px.blue() as u32;
        n += 1;
    }
    let n = n.max(1);
    let k = 0.85;
    Rgba(((r / n) as f32 * k) as u8, ((g / n) as f32 * k) as u8, ((b / n) as f32 * k) as u8, 255)
}

fn shade(c: Rgba, k: f32) -> Rgba {
    Rgba((c.0 as f32 * k).min(255.0) as u8, (c.1 as f32 * k).min(255.0) as u8, (c.2 as f32 * k).min(255.0) as u8, c.3)
}

fn light(c: Rgba) -> bool {
    c.0 as u32 * 3 + c.1 as u32 * 6 + c.2 as u32 > 1500
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// 0..1 over [a, b] of t, eased.
fn span(t: f32, a: f32, b: f32) -> f32 {
    smooth(((t - a) / (b - a)).clamp(0.0, 1.0))
}

pub struct ShelfView {
    incoming: Arc<Mutex<Option<Vec<ShelfDisc>>>>,
    rows: [Vec<ShelfDisc>; 3],
    ready: bool,
    row: usize,
    sel: [usize; 3],
    scroll: [f32; 3],
    appear: f32,
    pub closing: bool,
    /// How far the chosen case has slid out of the shelf.
    pull: f32,
    /// Seconds into inserting a disc / ejecting one.
    inserting: Option<(f32, ShelfDisc)>,
    ejecting: Option<f32>,
    /// What Bay A holds now (the virtual tray).
    current: Tray,
    has_real: bool,
    sent: bool,
    labels: RefCell<HashMap<PathBuf, Pixmap>>,
    colours: RefCell<HashMap<PathBuf, Rgba>>,
    time: f32,
}

impl ShelfView {
    pub fn new(drive: &Drive) -> ShelfView {
        let incoming = Arc::new(Mutex::new(None));
        let out = incoming.clone();
        // Looking through a big library (and loading covers) happens off
        // the UI thread; discs seen before come straight from the cache.
        std::thread::Builder::new()
            .name("shelf".into())
            .spawn(move || {
                let discs = drive::shelf_scan();
                *out.lock().unwrap() = Some(discs.clone());
                for d in discs {
                    if COVERS.lock().unwrap().get_or_insert_with(Default::default).contains_key(&d.path) {
                        continue;
                    }
                    let pix = d.cover.as_ref().and_then(|c| crate::music::load_cover(c, 220)).map(Arc::new);
                    COVERS.lock().unwrap().get_or_insert_with(Default::default).insert(d.path.clone(), pix);
                }
            })
            .expect("shelf thread");
        ShelfView {
            incoming,
            rows: Default::default(),
            ready: false,
            row: 0,
            sel: [0; 3],
            scroll: [0.0; 3],
            appear: 0.0,
            closing: false,
            pull: 0.0,
            inserting: None,
            ejecting: None,
            current: drive.tray(),
            has_real: drive.has_real(),
            sent: false,
            labels: RefCell::new(HashMap::new()),
            colours: RefCell::new(HashMap::new()),
            time: 0.0,
        }
    }

    pub fn gone(&self) -> bool {
        self.closing && self.appear <= 0.0
    }

    fn chosen(&self) -> Option<&ShelfDisc> {
        self.rows[self.row].get(self.sel[self.row])
    }

    fn in_bay(&self, d: &ShelfDisc) -> bool {
        self.current == Tray::Disc(d.path.clone())
    }

    /// Advance; returns an event when the tray should move.
    pub fn tick(&mut self, dt: f32) -> Option<ShelfEvent> {
        self.time += dt;
        if !self.ready {
            if let Some(discs) = self.incoming.lock().unwrap().take() {
                for d in discs {
                    self.rows[row_of(d.class)].push(d);
                }
                // start on the disc that's in, else the first shelf with discs
                let here = (0..3).find_map(|r| self.rows[r].iter().position(|d| self.current == Tray::Disc(d.path.clone())).map(|i| (r, i)));
                if let Some((r, i)) = here {
                    self.row = r;
                    self.sel[r] = i;
                } else if let Some(r) = (0..3).find(|&r| !self.rows[r].is_empty()) {
                    self.row = r;
                }
                for r in 0..3 {
                    self.scroll[r] = self.target_scroll(r);
                }
                self.ready = true;
            }
        }
        if self.closing {
            self.appear = (self.appear - dt / 0.22).max(0.0);
        } else {
            self.appear = (self.appear + dt / 0.25).min(1.0);
        }
        self.pull = (self.pull + dt / 0.3).min(1.0);
        for r in 0..3 {
            let t = self.target_scroll(r);
            self.scroll[r] += (t - self.scroll[r]) * (1.0 - (-dt * 14.0).exp());
        }
        let mut ev = None;
        if let Some((t, d)) = &mut self.inserting {
            *t += dt;
            if *t >= 1.15 && !self.sent {
                self.sent = true;
                self.current = Tray::Disc(d.path.clone());
                ev = Some(ShelfEvent::Tray(self.current.clone()));
            }
            if *t >= 1.7 && !self.closing {
                self.closing = true;
            }
        }
        if let Some(t) = &mut self.ejecting {
            *t += dt;
            if *t >= 1.1 {
                self.ejecting = None;
            }
        }
        ev
    }

    /// Spines' left edges on a shelf, from the shelf's own left end.
    fn offsets(&self, r: usize) -> Vec<f32> {
        let mut x = 0.0;
        self.rows[r]
            .iter()
            .map(|d| {
                let at = x;
                x += spine(d.class).0 + GAP;
                at
            })
            .collect()
    }

    fn target_scroll(&self, r: usize) -> f32 {
        let offs = self.offsets(r);
        let Some(&at) = offs.get(self.sel[r]) else { return 0.0 };
        let total = offs.last().map(|&l| l + 24.0).unwrap_or(0.0);
        let inner = X1 - X0 - 20.0;
        if total <= inner {
            return 0.0;
        }
        (at - inner * 0.5).clamp(0.0, total - inner)
    }

    pub fn handle(&mut self, a: Action, audio: &Audio) -> Option<ShelfEvent> {
        if self.closing || self.inserting.is_some() {
            return None;
        }
        match a {
            Action::Back | Action::Home | Action::Click(..) => {
                ui::close_sound(audio);
                self.closing = true;
                return Some(ShelfEvent::Close);
            }
            Action::Up | Action::Down => {
                let d: isize = if a == Action::Up { -1 } else { 1 };
                let r = self.row as isize + d;
                if (0..3).contains(&r) {
                    // land on the spine nearest the one you were on
                    let x = self.offsets(self.row).get(self.sel[self.row]).copied().unwrap_or(0.0) - self.scroll[self.row];
                    self.row = r as usize;
                    let offs = self.offsets(self.row);
                    if !offs.is_empty() {
                        self.sel[self.row] = offs
                            .iter()
                            .enumerate()
                            .min_by(|a, b| (a.1 - self.scroll[self.row] - x).abs().total_cmp(&(b.1 - self.scroll[self.row] - x).abs()))
                            .map(|(i, _)| i)
                            .unwrap_or(0);
                    }
                    self.pull = 0.0;
                    ui::tick(audio, self.row);
                } else {
                    ui::thud(audio);
                }
            }
            Action::Left | Action::Right => {
                let n = self.rows[self.row].len();
                let s = self.sel[self.row] as isize + if a == Action::Left { -1 } else { 1 };
                if n > 0 && (0..n as isize).contains(&s) {
                    self.sel[self.row] = s as usize;
                    self.pull = 0.0;
                    ui::tick(audio, s as usize);
                } else {
                    ui::thud(audio);
                }
            }
            Action::Confirm => {
                let Some(d) = self.chosen().cloned() else {
                    ui::thud(audio);
                    return None;
                };
                if self.in_bay(&d) {
                    // already in: just go back to it
                    ui::close_sound(audio);
                    self.closing = true;
                    return Some(ShelfEvent::Close);
                }
                ui::confirm_sound(audio);
                self.inserting = Some((0.0, d));
                self.ejecting = None;
                // the old disc comes out first
                if matches!(self.current, Tray::Disc(_)) {
                    self.current = Tray::Open;
                    return Some(ShelfEvent::Tray(Tray::Open));
                }
            }
            Action::Alt => {
                if matches!(self.current, Tray::Disc(_) | Tray::Auto) && self.ejecting.is_none() {
                    ui::open_sound(audio);
                    self.ejecting = Some(0.0);
                    self.current = Tray::Open;
                    return Some(ShelfEvent::Tray(Tray::Open));
                }
                ui::thud(audio);
            }
            Action::Start if self.has_real && self.current != Tray::Auto => {
                ui::confirm_sound(audio);
                self.closing = true;
                return Some(ShelfEvent::Tray(Tray::Auto));
            }
            _ => {}
        }
        None
    }

    fn colour(&self, d: &ShelfDisc) -> Rgba {
        if let Some(c) = self.colours.borrow().get(&d.path) {
            return *c;
        }
        let c = match cover_of(&d.path) {
            Some(p) => cover_colour(&p),
            None if d.cover.is_some() => return name_colour(&d.label),
            None => name_colour(&d.label),
        };
        self.colours.borrow_mut().insert(d.path.clone(), c);
        c
    }

    pub fn draw(&self, pix: &mut Pixmap, text: &mut Text) {
        let a = smooth(self.appear);
        if a <= 0.0 {
            return;
        }
        gfx::darken(pix, 1.0 - 0.9 * a);
        let slide = (1.0 - a) * 50.0;
        self.draw_case_column(pix, text, a);
        self.draw_bookcase(pix, text, a, slide);
        let mut hints: Vec<(&str, &str)> = vec![("I", "Insert"), ("III", "Eject"), ("II", "Back")];
        if self.has_real && self.current != Tray::Auto {
            hints.insert(2, ("Start", "Disc drive"));
        }
        ui::hints_at(pix, text, &hints, a);
    }

    fn draw_bookcase(&self, pix: &mut Pixmap, text: &mut Text, a: f32, slide: f32) {
        let (x0, x1) = (X0 + slide, X1 + slide);
        let top = BOARD[0] - 124.0;
        let bottom = BOARD[2] + BOARD_H + 4.0;
        // back panel: dark stained wood, faint grain
        fill_rounded(pix, x0 - 10.0, top - 10.0, x1 - x0 + 20.0, bottom - top + 14.0, 4.0, Rgba(36, 25, 19, 255).alpha(a));
        fill_rounded(pix, x0, top, x1 - x0, bottom - top - BOARD_H, 2.0, Rgba(22, 15, 12, 255).alpha(a));
        let mut seed = 7u32;
        for _ in 0..26 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let y = top + (seed >> 8) as f32 % (bottom - top - 12.0);
            gfx::line(pix, x0 + 2.0, y, x1 - 2.0, y + ((seed & 7) as f32 - 3.5) * 0.6, Rgba(44, 30, 22, 255).alpha(0.5 * a), 1.0);
        }
        // the sides catch a little light
        gfx::fill_rect(pix, x0 - 10.0, top - 10.0, 3.0, bottom - top + 14.0, Rgba(92, 64, 46, 255).alpha(0.6 * a));
        for r in 0..3 {
            let by = BOARD[r];
            // shadow under the shelf above
            if r > 0 {
                gfx::fill_rect(pix, x0, BOARD[r - 1] + BOARD_H, x1 - x0, 10.0, Rgba(0, 0, 0, 90).alpha(a));
            }
            self.draw_row(pix, text, r, x0, x1, by, a);
            // the board
            gfx::fill_rect(pix, x0 - 10.0, by, x1 - x0 + 20.0, BOARD_H, Rgba(104, 72, 50, 255).alpha(a));
            gfx::fill_rect(pix, x0 - 10.0, by, x1 - x0 + 20.0, 1.5, Rgba(160, 118, 84, 255).alpha(a));
            gfx::fill_rect(pix, x0 - 10.0, by + BOARD_H - 1.5, x1 - x0 + 20.0, 1.5, Rgba(50, 34, 24, 255).alpha(a));
            // a label-maker strip on the board's edge
            let on = r == self.row;
            let w = text.measure(Weight::SemiBold, NAMES[r], 7.5) + 10.0;
            fill_rounded(pix, x0 + 6.0, by + 1.0, w, BOARD_H - 2.0, 1.5, if on { VFD } else { Rgba(232, 226, 210, 255) }.alpha(a));
            text.draw(pix, Weight::SemiBold, NAMES[r], 7.5, x0 + 11.0, by + BOARD_H - 2.2, Rgba(20, 20, 24, 255).alpha(a), Align::Left);
        }
        if !self.ready {
            text.draw(pix, Weight::Regular, "Looking through your discs…", 13.0, (x0 + x1) / 2.0, BOARD[1] - 40.0, Rgba::WHITE.alpha(0.6 * a), Align::Center);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_row(&self, pix: &mut Pixmap, text: &mut Text, r: usize, x0: f32, x1: f32, by: f32, a: f32) {
        if self.ready && self.rows[r].is_empty() {
            let col = Rgba::WHITE.alpha(if r == self.row { 0.55 } else { 0.25 } * a);
            text.draw(pix, Weight::Regular, EMPTY[r], 12.0, (x0 + x1) / 2.0, by - 44.0, col, Align::Center);
            if r == self.row {
                fill_rounded(pix, (x0 + x1) / 2.0 - 70.0, by - 64.0, 140.0, 30.0, 4.0, Rgba::WHITE.alpha(0.05 * a));
            }
            return;
        }
        let offs = self.offsets(r);
        let mut inner = Mask::new(pix.width(), pix.height());
        if let (Some(m), Some(p)) = (inner.as_mut(), gfx::rounded_rect(x0, by - 130.0, x1 - x0, 130.0, 0.0)) {
            m.fill_path(&p, FillRule::Winding, false, Transform::identity());
        }
        for (i, d) in self.rows[r].iter().enumerate() {
            let (sw, sh) = spine(d.class);
            let x = x0 + 10.0 + offs[i] - self.scroll[r];
            if x + sw < x0 || x > x1 {
                continue;
            }
            let chosen = r == self.row && i == self.sel[r];
            let taken = self.inserting.as_ref().is_some_and(|(_, t)| t.path == d.path);
            // the chosen one is drawn pulled up out of the row
            let lift = if chosen { 6.0 + 10.0 * smooth(self.pull) } else { 0.0 };
            let y = by - sh - lift;
            if taken {
                // its gap on the shelf
                gfx::fill_rect(pix, x, by - sh, sw, sh, Rgba(0, 0, 0, 120).alpha(a));
                continue;
            }
            self.draw_spine(pix, text, d, x, y, sw, sh, a, inner.as_ref());
            if chosen {
                if let Some(p) = gfx::rounded_rect(x - 1.5, y - 1.5, sw + 3.0, sh + 3.0, 2.0) {
                    let pulse = 0.6 + 0.4 * (self.time * 4.0).sin().abs();
                    gfx::stroke_path(pix, &p, VFD.alpha(pulse * a), 2.0);
                }
            }
            if self.in_bay(d) {
                // a little teal tab: this one's case is empty, the disc is in Bay A
                fill_rounded(pix, x + sw / 2.0 - 3.0, by - 7.0 - lift, 6.0, 5.0, 1.0, VFD.alpha(a));
            }
        }
        // a bookend holds the row up
        if let (Some(&last), Some(d)) = (offs.last(), self.rows[r].last()) {
            let ex = x0 + 10.0 + last + spine(d.class).0 + GAP + 1.0 - self.scroll[r];
            if ex + 8.0 < x1 {
                fill_rounded(pix, ex, by - 64.0, 4.0, 64.0, 1.0, Rgba(150, 156, 166, 255).alpha(a));
                gfx::fill_rect(pix, ex, by - 3.0, 26.0, 3.0, Rgba(120, 126, 136, 255).alpha(a));
                gfx::fill_rect(pix, ex, by - 64.0, 1.0, 64.0, Rgba(220, 226, 232, 255).alpha(a));
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_spine(&self, pix: &mut Pixmap, text: &mut Text, d: &ShelfDisc, x: f32, y: f32, sw: f32, sh: f32, a: f32, clip: Option<&Mask>) {
        let c = self.colour(d);
        let body = match d.class {
            DiscClass::Game => shade(c, 0.55),
            DiscClass::Audio => c,
            DiscClass::Video => Rgba(20, 20, 24, 255),
            DiscClass::Data => Rgba(70, 74, 82, 255),
        };
        let mut s = Pixmap::new(sw.ceil() as u32, sh.ceil() as u32).unwrap();
        gfx::fill_rect(&mut s, 0.0, 0.0, sw, sh, body);
        let (mut lab_top, mut lab_bottom) = (8.0, 8.0);
        match d.class {
            DiscClass::Game => {
                // the Tandem case's teal cap and foot
                gfx::fill_rect(&mut s, 0.0, 0.0, sw, 14.0, VFD);
                gfx::fill_rect(&mut s, 0.0, 14.0, sw, 1.0, Rgba(0, 0, 0, 120));
                gfx::fill_rect(&mut s, 0.0, sh - 6.0, sw, 6.0, Rgba(230, 236, 240, 255));
                lab_top = 18.0;
                lab_bottom = 9.0;
            }
            DiscClass::Audio => {
                // jewel case: clear hinge edges
                gfx::fill_rect(&mut s, 0.0, 0.0, 2.0, sh, Rgba(255, 255, 255, 120));
                gfx::fill_rect(&mut s, sw - 1.0, 0.0, 1.0, sh, Rgba(255, 255, 255, 60));
                gfx::fill_rect(&mut s, 0.0, 0.0, sw, 3.0, Rgba(255, 255, 255, 90));
                gfx::fill_rect(&mut s, 0.0, sh - 3.0, sw, 3.0, Rgba(255, 255, 255, 90));
            }
            DiscClass::Video => {
                gfx::fill_rect(&mut s, 0.0, 0.0, sw, 20.0, c);
                gfx::fill_rect(&mut s, 0.0, sh - 8.0, sw, 8.0, c);
                lab_top = 24.0;
                lab_bottom = 11.0;
            }
            DiscClass::Data => {
                gfx::fill_rect(&mut s, 0.0, 0.0, sw, 2.0, Rgba(255, 255, 255, 60));
            }
        }
        // the title, top to bottom
        let len = sh - lab_top - lab_bottom;
        let key = d.path.clone();
        if !self.labels.borrow().contains_key(&key) {
            let size = (sw * 0.4).clamp(7.5, 10.0);
            let mut l = Pixmap::new(len.max(1.0) as u32, sw.ceil() as u32).unwrap();
            let fg = if light(body) { Rgba(20, 20, 24, 255) } else { Rgba(240, 240, 236, 255) };
            let mut label = d.label.clone();
            while label.chars().count() > 3 && text.measure(Weight::SemiBold, &label, size) > len - 4.0 {
                label = format!("{}…", label.chars().take(label.chars().count().saturating_sub(2)).collect::<String>().trim_end());
            }
            text.draw(&mut l, Weight::SemiBold, &label, size, 2.0, sw * 0.5 + size * 0.36, fg, Align::Left);
            self.labels.borrow_mut().insert(key.clone(), l);
        }
        if let Some(l) = self.labels.borrow().get(&key) {
            let t = Transform::from_rotate(90.0).post_translate(sw, lab_top);
            s.draw_pixmap(0, 0, l.as_ref(), &PixmapPaint::default(), t, None);
        }
        // a touch of light down one edge, shadow down the other
        gfx::fill_rect(&mut s, sw - 1.0, 0.0, 1.0, sh, Rgba(0, 0, 0, 70));
        let paint = PixmapPaint { opacity: a, quality: FilterQuality::Nearest, ..Default::default() };
        pix.draw_pixmap(0, 0, s.as_ref(), &paint, Transform::from_translate(x.round(), y.round()), clip);
    }

    /// The disc in your hands, the words about it, and the console it goes in.
    fn draw_case_column(&self, pix: &mut Pixmap, text: &mut Text, a: f32) {
        let ins = self.inserting.as_ref().map(|(t, _)| *t);
        let d = self.inserting.as_ref().map(|(_, d)| d).or(self.chosen());
        let (title, sub) = match (self.ready, self.rows.iter().all(|r| r.is_empty())) {
            (false, _) => ("Disc Shelf".to_string(), String::new()),
            (true, true) => ("Disc Shelf".to_string(), "Empty".to_string()),
            (true, false) => {
                let n: usize = self.rows.iter().map(|r| r.len()).sum();
                ("Disc Shelf".to_string(), format!("{n} disc{}", if n == 1 { "" } else { "s" }))
            }
        };
        text.draw_shadowed(pix, Weight::SemiBold, &title, 22.0, 32.0, 52.0, Rgba::WHITE.alpha(a), Align::Left);
        text.draw_shadowed(pix, Weight::Regular, &sub, 12.0, 32.0, 70.0, Rgba::WHITE.alpha(0.55 * a), Align::Left);

        // the console's front, with Bay A
        let tray = match (ins, self.ejecting) {
            (Some(t), _) => span(t, 0.0, 0.35) * (1.0 - span(t, 0.8, 1.15)),
            (None, Some(t)) => span(t, 0.0, 0.3) * (1.0 - span(t, 0.75, 1.05)),
            _ => 0.0,
        };
        let slot_y = SLAB_Y + 12.0;
        // the tray, out toward you
        if tray > 0.0 {
            let depth = TRAY_DEPTH * tray;
            fill_rounded(pix, SLOT_X, slot_y, SLOT_W, depth, 3.0, Rgba(28, 30, 34, 255).alpha(a));
            gfx::fill_rect(pix, SLOT_X, slot_y + depth - 3.0, SLOT_W, 3.0, Rgba(60, 64, 70, 255).alpha(a));
            if let Some(p) = gfx::circle(SLOT_X + SLOT_W / 2.0, slot_y + depth - TRAY_DEPTH / 2.0, 24.0) {
                gfx::stroke_path(pix, &p, Rgba(70, 74, 80, 255).alpha(a), 1.0);
            }
        }
        // the slab
        fill_rounded(pix, 24.0, SLAB_Y - 6.0, 216.0, 30.0, 5.0, Rgba(30, 32, 37, 255).alpha(a));
        gfx::fill_rect(pix, 27.0, SLAB_Y - 6.0, 210.0, 1.0, Rgba(255, 255, 255, 40).alpha(a));
        gfx::fill_rect(pix, SLOT_X, slot_y - 1.0, SLOT_W, 2.0, Rgba(0, 0, 0, 255).alpha(a));
        text.draw(pix, Weight::Medium, "A", 8.0, SLOT_X - 9.0, slot_y + 3.0, Rgba::WHITE.alpha(0.5 * a), Align::Left);
        // its little VFD
        let vfd = match (ins, self.ejecting, &self.current) {
            (Some(t), _, _) if t >= 1.15 => "READ",
            (Some(t), _, _) if t < 1.15 => "OPEN",
            (_, Some(_), _) => "OPEN",
            (_, _, Tray::Open) => "OPEN",
            (_, _, Tray::Auto) => "DRIVE",
            _ => "DISC",
        };
        fill_rounded(pix, 176.0, SLAB_Y + 1.0, 52.0, 16.0, 2.0, Rgba(2, 8, 10, 255).alpha(a));
        let blink = if vfd == "READ" { 0.5 + 0.5 * (self.time * 10.0).sin().signum() } else { 1.0 };
        text.draw(pix, Weight::Medium, vfd, 9.0, 202.0, SLAB_Y + 12.5, VFD.alpha(a * blink.max(0.35)), Align::Center);

        let Some(d) = d else {
            if self.ready {
                let col = Rgba::WHITE.alpha(0.6 * a);
                let lines: &[&str] = if self.rows.iter().all(|r| r.is_empty()) {
                    &["Your shelf is empty.", "", "Put disc images (.iso, .cue),", "album folders and game discs", "in Documents/Discs and they", "show up here."]
                } else {
                    &["Nothing on this shelf yet."]
                };
                for (i, l) in lines.iter().enumerate() {
                    text.draw(pix, Weight::Regular, l, 12.0, 32.0, 130.0 + i as f32 * 18.0, col, Align::Left);
                }
            }
            return;
        };

        // where the case sits: sliding in from the shelf as it's chosen
        let k = smooth(self.pull);
        let (cw, ch) = case(d.class);
        let (cx, cy) = (CX + (1.0 - k) * 60.0, CY);
        let ca = a * k * if let Some(t) = ins { 1.0 - span(t, 1.0, 1.5) } else { 1.0 };
        self.draw_case(pix, text, d, cx - cw / 2.0, cy - ch / 2.0, cw, ch, ca);

        // the words, fading while the disc goes in
        let ta = a * k * if let Some(t) = ins { 1.0 - span(t, 0.0, 0.3) } else { 1.0 };
        let ty = 292.0;
        text.draw_shadowed(pix, Weight::SemiBold, &fit(&d.label, 24), 15.0, 32.0, ty, Rgba::WHITE.alpha(ta), Align::Left);
        let by = d.artist.clone().map(|s| fit(&s, 30)).unwrap_or_default();
        let line2 = if by.is_empty() { d.kind.clone() } else { by.clone() };
        text.draw_shadowed(pix, Weight::Regular, &line2, 12.0, 32.0, ty + 18.0, Rgba::WHITE.alpha(0.7 * ta), Align::Left);
        if !by.is_empty() {
            text.draw_shadowed(pix, Weight::Regular, &d.kind, 11.0, 32.0, ty + 34.0, Rgba::WHITE.alpha(0.5 * ta), Align::Left);
        }
        if self.in_bay(d) && ins.is_none() {
            let w = text.measure(Weight::SemiBold, "IN BAY A", 8.5) + 12.0;
            fill_rounded(pix, 236.0 - w, ty - 12.0, w, 14.0, 3.0, VFD.alpha(ta));
            text.draw(pix, Weight::SemiBold, "IN BAY A", 8.5, 236.0 - w / 2.0, ty - 2.0, Rgba(6, 20, 20, 255).alpha(ta), Align::Center);
        }

        // the disc on its way to the tray
        if let Some(t) = ins {
            if t > 0.2 {
                let p = span(t, 0.2, 0.8);
                let tray_c = (SLOT_X + SLOT_W / 2.0, slot_y + TRAY_DEPTH * tray - TRAY_DEPTH / 2.0);
                let (x, y) = (lerp(cx, tray_c.0, p), lerp(cy, tray_c.1, p) - (p * std::f32::consts::PI).sin() * 30.0);
                let r = lerp(52.0, 24.0, p);
                // hidden by the slab once the tray has pulled it in
                if !(t > 0.8 && y < slot_y + 4.0) {
                    self.draw_disc(pix, d, x, y, r, a * (1.0 - span(t, 1.05, 1.15)), t * 3.0);
                }
            }
        }
        if let Some(t) = self.ejecting {
            // the old disc rides out on the tray and is lifted away
            let rise = span(t, 0.35, 0.75);
            let (x, y) = (SLOT_X + SLOT_W / 2.0, slot_y + TRAY_DEPTH * tray - TRAY_DEPTH / 2.0 - rise * 40.0);
            if tray > 0.3 || rise > 0.0 {
                let r = 24.0;
                if let Some(p) = gfx::circle(x, y, r) {
                    gfx::fill_path(pix, &p, Rgba(200, 206, 214, 255).alpha(a * (1.0 - rise)));
                }
                if let Some(p) = gfx::circle(x, y, r * 0.22) {
                    gfx::fill_path(pix, &p, Rgba(20, 22, 26, 255).alpha(a * (1.0 - rise)));
                }
            }
        }
    }

    /// The case in your hands.
    #[allow(clippy::too_many_arguments)]
    fn draw_case(&self, pix: &mut Pixmap, text: &mut Text, d: &ShelfDisc, x: f32, y: f32, w: f32, h: f32, a: f32) {
        if a <= 0.0 {
            return;
        }
        fill_rounded(pix, x + 6.0, y + 8.0, w, h, 4.0, Rgba(0, 0, 0, 110).alpha(a));
        let c = self.colour(d);
        let (fx, fw) = match d.class {
            // a jewel case's front starts after its hinge
            DiscClass::Audio => (x + 12.0, w - 12.0),
            _ => (x, w),
        };
        let body = match d.class {
            DiscClass::Video => Rgba(16, 16, 20, 255),
            DiscClass::Game => Rgba(24, 28, 34, 255),
            _ => shade(c, 0.5),
        };
        fill_rounded(pix, x, y, w, h, 3.0, body.alpha(a));
        // the artwork, framed as each kind of case frames it
        let (ax, ay, aw, ah) = match d.class {
            DiscClass::Game => (fx + 6.0, y + 22.0, fw - 12.0, h - 28.0),
            DiscClass::Video => (fx + 5.0, y + 5.0, fw - 10.0, h - 10.0),
            DiscClass::Audio => (fx + 3.0, y + 3.0, fw - 6.0, h - 6.0),
            DiscClass::Data => (fx + 4.0, y + 4.0, fw - 8.0, h - 8.0),
        };
        match cover_of(&d.path) {
            Some(art) => {
                let mut mask = Mask::new(pix.width(), pix.height());
                if let (Some(m), Some(p)) = (mask.as_mut(), gfx::rounded_rect(ax, ay, aw, ah, 1.5)) {
                    m.fill_path(&p, FillRule::Winding, true, Transform::identity());
                }
                let s = (aw / art.width() as f32).max(ah / art.height() as f32);
                let t = Transform::from_scale(s, s).post_translate(ax + (aw - art.width() as f32 * s) / 2.0, ay + (ah - art.height() as f32 * s) / 2.0);
                let paint = PixmapPaint { opacity: a, quality: FilterQuality::Bilinear, ..Default::default() };
                pix.draw_pixmap(0, 0, art.as_ref().as_ref(), &paint, t, mask.as_ref());
            }
            None => self.draw_made_cover(pix, text, d, ax, ay, aw, ah, c, a),
        }
        match d.class {
            DiscClass::Game => {
                // the Tandem case's banner
                gfx::fill_rect(pix, x, y, w, 18.0, VFD.alpha(a));
                text.draw(pix, Weight::SemiBold, "INTELLA TANDEM", 8.5, x + w / 2.0, y + 12.5, Rgba(6, 22, 22, 255).alpha(a), Align::Center);
            }
            DiscClass::Audio => {
                // hinge, and light on the plastic
                gfx::fill_rect(pix, x, y, 12.0, h, Rgba(0, 0, 0, 90).alpha(a));
                for i in 0..4 {
                    gfx::line(pix, x + 3.0 + i as f32 * 2.0, y + 4.0, x + 3.0 + i as f32 * 2.0, y + h - 4.0, Rgba(255, 255, 255, 30).alpha(a), 1.0);
                }
                let mut pb = tiny_skia::PathBuilder::new();
                pb.move_to(fx + fw * 0.45, y);
                pb.line_to(fx + fw * 0.75, y);
                pb.line_to(fx + fw * 0.3, y + h);
                pb.line_to(fx, y + h);
                pb.line_to(fx, y + h * 0.75);
                pb.close();
                if let Some(p) = pb.finish() {
                    gfx::fill_path(pix, &p, Rgba(255, 255, 255, 18).alpha(a));
                }
            }
            DiscClass::Video => {
                gfx::fill_rect(pix, fx + 5.0, y + 5.0, fw - 10.0, 14.0, Rgba(0, 0, 0, 140).alpha(a));
                text.draw(pix, Weight::SemiBold, "DVD VIDEO", 8.0, fx + fw / 2.0, y + 15.0, Rgba::WHITE.alpha(0.9 * a), Align::Center);
            }
            DiscClass::Data => {}
        }
        if let Some(p) = gfx::rounded_rect(x, y, w, h, 3.0) {
            gfx::stroke_path(pix, &p, Rgba(255, 255, 255, 50).alpha(a), 1.0);
        }
    }

    /// A cover for a disc that came without one.
    #[allow(clippy::too_many_arguments)]
    fn draw_made_cover(&self, pix: &mut Pixmap, text: &mut Text, d: &ShelfDisc, x: f32, y: f32, w: f32, h: f32, c: Rgba, a: f32) {
        let steps = 12;
        for i in 0..steps {
            let t = i as f32 / steps as f32;
            gfx::fill_rect(pix, x, y + h * t, w, h / steps as f32 + 1.0, shade(c, 1.05 - 0.6 * t).alpha(a));
        }
        // concentric rings, like light on a disc
        for k in 1..6 {
            if let Some(p) = gfx::circle(x + w * 0.72, y + h * 0.7, k as f32 * w * 0.12) {
                gfx::stroke_path(pix, &p, Rgba::WHITE.alpha(0.07 * a), 1.0);
            }
        }
        // the title, set in up to three lines
        let words: Vec<&str> = d.label.split_whitespace().collect();
        let mut lines: Vec<String> = Vec::new();
        let mut cur = String::new();
        for wd in words {
            let next = if cur.is_empty() { wd.to_string() } else { format!("{cur} {wd}") };
            if text.measure(Weight::SemiBold, &next, 16.0) > w - 20.0 && !cur.is_empty() {
                lines.push(std::mem::take(&mut cur));
                cur = wd.to_string();
            } else {
                cur = next;
            }
        }
        if !cur.is_empty() {
            lines.push(cur);
        }
        for (i, l) in lines.iter().take(3).enumerate() {
            text.draw(pix, Weight::SemiBold, &fit(l, 18), 16.0, x + 10.0, y + 28.0 + i as f32 * 19.0, Rgba::WHITE.alpha(0.95 * a), Align::Left);
        }
        if let Some(by) = &d.artist {
            text.draw(pix, Weight::Regular, &fit(by, 22), 10.0, x + 10.0, y + h - 12.0, Rgba::WHITE.alpha(0.75 * a), Align::Left);
        }
    }

    /// A disc out of its case: silver, with the cover printed on it if
    /// there is one.
    #[allow(clippy::too_many_arguments)]
    fn draw_disc(&self, pix: &mut Pixmap, d: &ShelfDisc, x: f32, y: f32, r: f32, a: f32, spin: f32) {
        let Some(p) = gfx::circle(x, y, r) else { return };
        gfx::fill_path(pix, &p, Rgba(196, 202, 212, 255).alpha(a));
        if let Some(art) = cover_of(&d.path) {
            if let Some(mut m) = Mask::new(pix.width(), pix.height()) {
                if let Some(q) = gfx::circle(x, y, r * 0.96) {
                    m.fill_path(&q, FillRule::Winding, true, Transform::identity());
                }
                let s = 2.0 * r / art.width() as f32;
                let t = Transform::from_translate(-(art.width() as f32) / 2.0, -(art.height() as f32) / 2.0).post_scale(s, s).post_rotate(spin.to_degrees() * 0.2).post_translate(x, y);
                pix.draw_pixmap(0, 0, art.as_ref().as_ref(), &PixmapPaint { opacity: 0.9 * a, quality: FilterQuality::Bilinear, ..Default::default() }, t, Some(&m));
            }
        } else {
            let c = self.colour(d);
            if let Some(q) = gfx::circle(x, y, r * 0.7) {
                gfx::stroke_path(pix, &q, c.alpha(0.8 * a), r * 0.5);
            }
        }
        // the rainbow sheen and the hub
        for k in 0..2 {
            let base = spin + k as f32 * std::f32::consts::PI;
            let mut pb = tiny_skia::PathBuilder::new();
            for i in 0..=8 {
                let ang = base + i as f32 / 8.0 * 0.8;
                let (px, py) = (x + r * 0.62 * ang.cos(), y + r * 0.62 * ang.sin());
                if i == 0 { pb.move_to(px, py) } else { pb.line_to(px, py) }
            }
            if let Some(q) = pb.finish() {
                gfx::stroke_path(pix, &q, Rgba(255, 255, 255, 90).alpha(a), r * 0.12);
            }
        }
        if let Some(q) = gfx::circle(x, y, r * 0.2) {
            gfx::fill_path(pix, &q, Rgba(230, 234, 240, 255).alpha(a));
        }
        if let Some(q) = gfx::circle(x, y, r * 0.08) {
            gfx::fill_path(pix, &q, Rgba(10, 12, 16, 255).alpha(a));
        }
        gfx::stroke_path(pix, &p, Rgba(255, 255, 255, 120).alpha(a), 1.0);
    }
}
