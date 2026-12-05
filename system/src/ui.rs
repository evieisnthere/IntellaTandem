//! Reusable pieces of the system UI: XMB-style lists with an option picker,
//! the on-screen keyboard, dialogs and notifications.
//!
//! Everything follows the Horizon look: no boxes around lists, luminous white
//! text, a soft light band behind the selected row.

use tiny_skia::{Color, GradientStop, LinearGradient, Paint, Pixmap, Point, SpreadMode, Transform};

use crate::art::{self, Art};
use crate::audio::{Audio, Tone, SCALE};
use crate::gfx::{self, fill_rounded, Align, Rgba, Text, Weight, H, W};
use crate::input::Action;

pub fn smooth(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// A soft horizontal band of light: the selection highlight.
pub fn band(pix: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, a: f32) {
    let c = |al: f32| Color::from_rgba(1.0, 1.0, 1.0, al.clamp(0.0, 1.0)).unwrap();
    if let Some(shader) = LinearGradient::new(
        Point::from_xy(x, 0.0),
        Point::from_xy(x + w, 0.0),
        vec![
            GradientStop::new(0.0, c(0.0)),
            GradientStop::new(0.12, c(0.13 * a)),
            GradientStop::new(0.7, c(0.09 * a)),
            GradientStop::new(1.0, c(0.0)),
        ],
        SpreadMode::Pad,
        Transform::identity(),
    ) {
        if let Some(p) = gfx::rounded_rect(x, y, w, h, h / 2.0) {
            let paint = Paint { shader, anti_alias: true, ..Default::default() };
            pix.fill_path(&p, &paint, tiny_skia::FillRule::Winding, Transform::identity(), None);
        }
    }
    gfx::line(pix, x + w * 0.1, y + h - 0.5, x + w * 0.8, y + h - 0.5, Rgba::WHITE.alpha(0.10 * a), 1.0);
}

pub fn tick(audio: &Audio, i: usize) {
    audio.note(SCALE[5 + i % 5], 0.1, Tone::Tick);
}

pub fn thud(audio: &Audio) {
    audio.note(SCALE[0] / 2.0, 0.22, Tone::Thud);
}

pub fn open_sound(audio: &Audio) {
    audio.note(SCALE[3], 0.16, Tone::Pluck);
    audio.note_after(SCALE[5], 0.16, Tone::Pluck, 0.06);
}

pub fn close_sound(audio: &Audio) {
    audio.note(SCALE[5], 0.14, Tone::Pluck);
    audio.note_after(SCALE[3], 0.12, Tone::Pluck, 0.07);
}

pub fn confirm_sound(audio: &Audio) {
    audio.note(SCALE[5], 0.15, Tone::Pluck);
    audio.note_after(SCALE[7], 0.15, Tone::Pluck, 0.06);
    audio.note_after(SCALE[9], 0.12, Tone::Pluck, 0.12);
}

// --------------------------------------------------------------------------
// Lists
// --------------------------------------------------------------------------

#[derive(Clone)]
pub enum Kind {
    /// Pick one of several values in the option picker.
    Choice { options: Vec<String>, current: usize },
    /// Does something when pressed.
    Button,
    /// Shows a value; cannot be pressed.
    Info,
}

#[derive(Clone)]
pub struct Row {
    pub id: u32,
    pub label: String,
    pub value: String,
    pub kind: Kind,
    pub enabled: bool,
}

impl Row {
    pub fn choice(id: u32, label: &str, options: &[&str], current: usize) -> Row {
        Row {
            id,
            label: label.into(),
            value: options.get(current).copied().unwrap_or("").into(),
            kind: Kind::Choice { options: options.iter().map(|s| s.to_string()).collect(), current },
            enabled: true,
        }
    }
    pub fn button(id: u32, label: &str, value: &str) -> Row {
        Row { id, label: label.into(), value: value.into(), kind: Kind::Button, enabled: true }
    }
    pub fn info(label: &str, value: &str) -> Row {
        Row { id: 0, label: label.into(), value: value.into(), kind: Kind::Info, enabled: true }
    }
    pub fn disabled(mut self) -> Row {
        self.enabled = false;
        self
    }
}

pub enum ListEvent {
    Back,
    Pressed(u32),
    /// A choice was applied: (row id, option index).
    Chosen(u32, usize),
    /// The picker moved to an option (for live previews).
    Preview(u32, usize),
    /// The picker was closed without choosing; undo any preview.
    Cancelled(u32, usize),
}

struct Picker {
    row: usize,
    sel: usize,
    appear: f32,
}

pub struct List {
    pub title: String,
    pub icon: Option<Art>,
    pub rows: Vec<Row>,
    pub sel: usize,
    /// Optional line under the list.
    pub note: Option<String>,
    scroll: f32,
    picker: Option<Picker>,
    appear: f32,
}

const ROW_H: f32 = 30.0;
const ROWS_TOP: f32 = 140.0;
const VISIBLE: usize = 9;
const LABEL_X: f32 = 122.0;
const VALUE_X: f32 = 596.0;

impl List {
    pub fn new(title: &str, icon: Option<Art>, rows: Vec<Row>) -> List {
        let sel = rows.iter().position(|r| r.enabled && !matches!(r.kind, Kind::Info)).unwrap_or(0);
        List { title: title.into(), icon, rows, sel, note: None, scroll: 0.0, picker: None, appear: 0.0 }
    }

    pub fn with_note(mut self, note: &str) -> List {
        self.note = Some(note.into());
        self
    }

    /// Replace the rows, keeping the selection where it can.
    pub fn set_rows(&mut self, rows: Vec<Row>) {
        let id = self.rows.get(self.sel).map(|r| r.id);
        self.rows = rows;
        if let Some(i) = id.and_then(|id| self.rows.iter().position(|r| r.id == id && id != 0)) {
            self.sel = i;
        }
        self.sel = self.sel.min(self.rows.len().saturating_sub(1));
        self.picker = None;
    }

    pub fn selected_id(&self) -> Option<u32> {
        self.rows.get(self.sel).map(|r| r.id)
    }

    pub fn picker_open(&self) -> bool {
        self.picker.is_some()
    }

    fn selectable(&self, i: usize) -> bool {
        self.rows.get(i).is_some_and(|r| !matches!(r.kind, Kind::Info))
    }

    pub fn tick(&mut self, dt: f32) {
        self.appear = (self.appear + dt / 0.22).min(1.0);
        if let Some(p) = &mut self.picker {
            p.appear = (p.appear + dt / 0.15).min(1.0);
        }
        let target = (self.sel as f32 - (VISIBLE as f32 - 1.0) / 2.0)
            .clamp(0.0, (self.rows.len() as f32 - VISIBLE as f32).max(0.0));
        self.scroll += (target - self.scroll) * (1.0 - (-dt * 14.0).exp());
    }

    pub fn handle(&mut self, a: Action, audio: &Audio) -> Option<ListEvent> {
        let a = match a {
            Action::Click(x, y) => self.hit(x as f32, y as f32)?,
            a => a,
        };
        if let Some(p) = &mut self.picker {
            let row = &self.rows[p.row];
            let Kind::Choice { options, current } = &row.kind else { return None };
            let (id, current, n) = (row.id, *current, options.len());
            match a {
                Action::Up | Action::Down => {
                    let next = if a == Action::Up { p.sel.checked_sub(1) } else { Some(p.sel + 1) };
                    match next.filter(|&s| s < n) {
                        Some(s) => {
                            p.sel = s;
                            tick(audio, s);
                            return Some(ListEvent::Preview(id, s));
                        }
                        None => thud(audio),
                    }
                }
                Action::Confirm => {
                    let s = p.sel;
                    self.picker = None;
                    self.apply(id, s);
                    confirm_sound(audio);
                    return Some(ListEvent::Chosen(id, s));
                }
                Action::Back | Action::Left => {
                    self.picker = None;
                    close_sound(audio);
                    return Some(ListEvent::Cancelled(id, current));
                }
                _ => {}
            }
            return None;
        }
        match a {
            Action::Up | Action::Down => {
                let mut i = self.sel;
                loop {
                    let next = if a == Action::Up { i.checked_sub(1) } else { Some(i + 1) };
                    match next.filter(|&n| n < self.rows.len()) {
                        Some(n) => {
                            i = n;
                            if self.selectable(i) {
                                self.sel = i;
                                tick(audio, i);
                                break;
                            }
                        }
                        None => {
                            thud(audio);
                            break;
                        }
                    }
                }
            }
            Action::Confirm | Action::Right => {
                let row = self.rows.get(self.sel)?;
                if !row.enabled {
                    thud(audio);
                    return None;
                }
                match &row.kind {
                    Kind::Choice { current, .. } => {
                        self.picker = Some(Picker { row: self.sel, sel: *current, appear: 0.0 });
                        open_sound(audio);
                    }
                    Kind::Button if a == Action::Confirm => {
                        open_sound(audio);
                        return Some(ListEvent::Pressed(row.id));
                    }
                    _ => {}
                }
            }
            Action::Back | Action::Left => {
                close_sound(audio);
                return Some(ListEvent::Back);
            }
            _ => {}
        }
        None
    }

    /// Set a choice row's current option (and its shown value).
    pub fn apply(&mut self, id: u32, option: usize) {
        if let Some(r) = self.rows.iter_mut().find(|r| r.id == id) {
            if let Kind::Choice { options, current } = &mut r.kind {
                *current = option;
                r.value = options[option].clone();
            }
        }
    }

    fn row_y(&self, i: usize) -> f32 {
        ROWS_TOP + (i as f32 - self.scroll) * ROW_H
    }

    fn hit(&mut self, x: f32, y: f32) -> Option<Action> {
        if let Some(p) = &mut self.picker {
            let (bx, by, _, n) = picker_box(&self.rows[p.row], ROWS_TOP + (p.row as f32 - self.scroll) * ROW_H);
            let start = picker_start(p.sel, n);
            if x >= bx {
                let i = ((y - by - 8.0) / 26.0).floor();
                if i >= 0.0 && (i as usize) < n.min(PICKER_ROWS) {
                    p.sel = start + i as usize;
                    return Some(Action::Confirm);
                }
            }
            return Some(Action::Back);
        }
        if x < 60.0 && y < 110.0 {
            return Some(Action::Back);
        }
        let i = (0..self.rows.len()).find(|&i| {
            let ry = self.row_y(i);
            y >= ry - 20.0 && y < ry + 10.0
        })?;
        if !self.selectable(i) {
            return None;
        }
        if i == self.sel {
            Some(Action::Confirm)
        } else {
            self.sel = i;
            None
        }
    }

    pub fn draw(&self, pix: &mut Pixmap, text: &mut Text) {
        let a = smooth(self.appear);
        let slide = (1.0 - a) * 24.0;
        if let Some(icon) = &self.icon {
            art::draw_tile(pix, icon, 50.0 + slide, 44.0, 56.0, 56.0, a, 0.6);
        }
        text.draw_shadowed(pix, Weight::SemiBold, &self.title, 24.0, LABEL_X + slide, 82.0, Rgba::WHITE.alpha(a), Align::Left);

        for (i, r) in self.rows.iter().enumerate() {
            let y = self.row_y(i);
            if y < ROWS_TOP - ROW_H * 0.6 || y > ROWS_TOP + ROW_H * (VISIBLE as f32 - 0.4) {
                continue;
            }
            // fade rows at the top and bottom of the window
            let top = ((y - (ROWS_TOP - ROW_H * 0.6)) / ROW_H).clamp(0.0, 1.0);
            let bottom = ((ROWS_TOP + ROW_H * (VISIBLE as f32 - 0.4) - y) / ROW_H).clamp(0.0, 1.0);
            let edge = top.min(bottom);
            let focused = i == self.sel;
            let info = matches!(r.kind, Kind::Info);
            if focused && !info {
                band(pix, LABEL_X - 20.0 + slide, y - 21.0, VALUE_X - LABEL_X + 40.0, 29.0, a * edge);
            }
            let base = if !r.enabled {
                0.32
            } else if focused {
                1.0
            } else if info {
                0.62
            } else {
                0.7
            };
            let weight = if focused && !info { Weight::SemiBold } else { Weight::Regular };
            text.draw_shadowed(pix, weight, &r.label, 15.0, LABEL_X + slide, y, Rgba::WHITE.alpha(a * edge * base), Align::Left);
            let picking = self.picker.as_ref().is_some_and(|p| p.row == i);
            if !r.value.is_empty() && !picking {
                let vc = if info { Rgba(255, 255, 255, 255) } else { Rgba(214, 226, 242, 255) };
                text.draw_shadowed(pix, Weight::Regular, &r.value, 14.0, VALUE_X + slide, y, vc.alpha(a * edge * base * 0.9), Align::Right);
            }
        }
        if let Some(note) = &self.note {
            let y = ROWS_TOP + ROW_H * (VISIBLE as f32 - 0.2).min(self.rows.len() as f32 + 0.6);
            text.draw_shadowed(pix, Weight::Regular, note, 12.0, LABEL_X + slide, y, Rgba(220, 228, 240, 255).alpha(a * 0.7), Align::Left);
        }
        if let Some(p) = &self.picker {
            self.draw_picker(pix, text, p);
        }
    }

    fn draw_picker(&self, pix: &mut Pixmap, text: &mut Text, p: &Picker) {
        let row = &self.rows[p.row];
        let Kind::Choice { options, current } = &row.kind else { return };
        let (x, y, w, n) = picker_box(row, self.row_y(p.row));
        let a = smooth(p.appear);
        let vis = n.min(PICKER_ROWS);
        let start = picker_start(p.sel, n);
        let h = vis as f32 * 26.0 + 16.0;
        fill_rounded(pix, x, y, w, h, 8.0, Rgba(8, 10, 18, 238).alpha(a));
        if start > 0 {
            chevron(pix, x + w - 16.0, y + 10.0, true, a);
        }
        if start + vis < n {
            chevron(pix, x + w - 16.0, y + h - 10.0, false, a);
        }
        for (i, o) in options.iter().enumerate().skip(start).take(vis) {
            let oy = y + 8.0 + (i - start) as f32 * 26.0 + 18.0;
            if i == p.sel {
                band(pix, x + 4.0, oy - 18.0, w - 8.0, 25.0, a);
            }
            if i == *current {
                if let Some(c) = gfx::circle(x + 16.0, oy - 5.0, 2.5) {
                    gfx::fill_path(pix, &c, Rgba::WHITE.alpha(a * 0.9));
                }
            }
            let (wt, al) = if i == p.sel { (Weight::SemiBold, 1.0) } else { (Weight::Regular, 0.68) };
            text.draw(pix, wt, o, 14.0, x + 28.0, oy, Rgba::WHITE.alpha(a * al), Align::Left);
        }
    }
}

const PICKER_ROWS: usize = 9;

fn chevron(pix: &mut Pixmap, x: f32, y: f32, up: bool, a: f32) {
    let d = if up { -3.0 } else { 3.0 };
    let c = Rgba::WHITE.alpha(0.55 * a);
    gfx::line(pix, x - 4.0, y - d / 2.0, x, y + d / 2.0, c, 1.4);
    gfx::line(pix, x + 4.0, y - d / 2.0, x, y + d / 2.0, c, 1.4);
}

/// First option shown when the picker has more options than fit.
fn picker_start(sel: usize, n: usize) -> usize {
    if n <= PICKER_ROWS {
        0
    } else {
        sel.saturating_sub(PICKER_ROWS / 2).min(n - PICKER_ROWS)
    }
}

/// Where a row's option picker sits: (x, y, width, option count).
fn picker_box(row: &Row, row_y: f32) -> (f32, f32, f32, usize) {
    let n = match &row.kind {
        Kind::Choice { options, .. } => options.len(),
        _ => 0,
    };
    let w = 220.0;
    let h = n.min(PICKER_ROWS) as f32 * 26.0 + 16.0;
    let y = (row_y - 20.0 - 8.0).min(H as f32 - 46.0 - h).max(24.0);
    (VALUE_X + 14.0 - w, y, w, n)
}

// --------------------------------------------------------------------------
// On-screen keyboard
// --------------------------------------------------------------------------

const KEYS: [&str; 4] = ["1234567890", "qwertyuiop", "asdfghjkl'", "zxcvbnm,.-"];
const SPECIAL: [&str; 4] = ["Shift", "Space", "Delete", "Done"];

pub enum OskEvent {
    Done(String),
    Cancel,
}

pub struct Osk {
    pub title: String,
    pub text: String,
    max: usize,
    r: usize,
    c: usize,
    shift: bool,
    appear: f32,
    time: f32,
}

const OSK_X: f32 = 120.0;
const OSK_Y: f32 = 200.0;
const KEY_W: f32 = 40.0;
const KEY_H: f32 = 34.0;

impl Osk {
    pub fn new(title: &str, initial: &str, max: usize) -> Osk {
        Osk { title: title.into(), text: initial.into(), max, r: 1, c: 0, shift: initial.is_empty(), appear: 0.0, time: 0.0 }
    }

    pub fn tick(&mut self, dt: f32) {
        self.appear = (self.appear + dt / 0.2).min(1.0);
        self.time += dt;
    }

    fn type_char(&mut self, ch: char, audio: &Audio) {
        if self.text.chars().count() < self.max {
            self.text.push(ch);
            tick(audio, self.text.len());
            self.shift = false;
        } else {
            thud(audio);
        }
    }

    fn key_at(&self, r: usize, c: usize) -> Option<char> {
        let ch = KEYS.get(r)?.chars().nth(c)?;
        Some(if self.shift { ch.to_ascii_uppercase() } else { ch })
    }

    pub fn handle(&mut self, a: Action, audio: &Audio) -> Option<OskEvent> {
        let a = match a {
            Action::Click(x, y) => {
                let (x, y) = (x as f32 - OSK_X, y as f32 - OSK_Y);
                if x < 0.0 || y < 0.0 {
                    return None;
                }
                let (r, c) = ((y / KEY_H) as usize, (x / KEY_W) as usize);
                if r > 4 || c > 9 {
                    return None;
                }
                self.r = r;
                self.c = if r == 4 { c * 4 / 10 } else { c };
                Action::Confirm
            }
            a => a,
        };
        match a {
            Action::Char(ch) => self.type_char(ch, audio),
            Action::Erase => {
                if self.text.pop().is_some() {
                    tick(audio, 2);
                } else {
                    thud(audio);
                }
            }
            Action::Up if self.r > 0 => {
                if self.r == 4 {
                    self.c = (self.c * 10 / 4 + 1).min(9);
                }
                self.r -= 1;
                tick(audio, self.r);
            }
            Action::Down if self.r < 4 => {
                self.r += 1;
                if self.r == 4 {
                    self.c = self.c * 4 / 10;
                }
                tick(audio, self.r);
            }
            Action::Left if self.c > 0 => {
                self.c -= 1;
                tick(audio, self.c);
            }
            Action::Right if self.c < if self.r == 4 { 3 } else { 9 } => {
                self.c += 1;
                tick(audio, self.c);
            }
            Action::Up | Action::Down | Action::Left | Action::Right => thud(audio),
            Action::Confirm => {
                if self.r < 4 {
                    if let Some(ch) = self.key_at(self.r, self.c) {
                        self.type_char(ch, audio);
                    }
                } else {
                    match self.c {
                        0 => {
                            self.shift = !self.shift;
                            tick(audio, 1);
                        }
                        1 => self.type_char(' ', audio),
                        2 => {
                            self.text.pop();
                            tick(audio, 2);
                        }
                        _ => return self.done(audio),
                    }
                }
            }
            Action::Start => return self.done(audio),
            Action::Back => {
                close_sound(audio);
                return Some(OskEvent::Cancel);
            }
            _ => {}
        }
        None
    }

    fn done(&self, audio: &Audio) -> Option<OskEvent> {
        let t = self.text.trim();
        if t.is_empty() {
            thud(audio);
            return None;
        }
        confirm_sound(audio);
        Some(OskEvent::Done(t.to_string()))
    }

    pub fn draw(&self, pix: &mut Pixmap, text: &mut Text) {
        let a = smooth(self.appear);
        gfx::darken(pix, 1.0 - 0.5 * a);
        text.draw_shadowed(pix, Weight::SemiBold, &self.title, 22.0, OSK_X, 100.0, Rgba::WHITE.alpha(a), Align::Left);
        // the text field
        let (fx, fy, fw) = (OSK_X, 120.0, KEY_W * 10.0);
        fill_rounded(pix, fx, fy, fw, 40.0, 6.0, Rgba(255, 255, 255, 22).alpha(a));
        gfx::line(pix, fx + 8.0, fy + 39.5, fx + fw - 8.0, fy + 39.5, Rgba::WHITE.alpha(0.5 * a), 1.0);
        let tw = text.draw(pix, Weight::Regular, &self.text, 18.0, fx + 12.0, fy + 27.0, Rgba::WHITE.alpha(a), Align::Left);
        if (self.time * 2.0).fract() < 0.6 {
            gfx::fill_rect(pix, fx + 14.0 + tw, fy + 10.0, 1.5, 22.0, Rgba::WHITE.alpha(a * 0.9));
        }
        text.draw(pix, Weight::Regular, &format!("{}/{}", self.text.chars().count(), self.max), 11.0,
                  fx + fw - 10.0, fy + 26.0, Rgba::WHITE.alpha(0.45 * a), Align::Right);
        // keys
        for r in 0..5 {
            let count = if r == 4 { 4 } else { 10 };
            for c in 0..count {
                let (x, w) = if r == 4 { (OSK_X + c as f32 * KEY_W * 2.5, KEY_W * 2.5) } else { (OSK_X + c as f32 * KEY_W, KEY_W) };
                let y = OSK_Y + r as f32 * KEY_H;
                let focused = r == self.r && c == self.c;
                let label = if r == 4 {
                    if c == 0 && self.shift { "SHIFT".to_string() } else { SPECIAL[c].to_string() }
                } else {
                    self.key_at(r, c).map(String::from).unwrap_or_default()
                };
                fill_rounded(pix, x + 2.0, y + 2.0, w - 4.0, KEY_H - 4.0, 5.0,
                             if focused { Rgba(255, 255, 255, 210).alpha(a) } else { Rgba(255, 255, 255, 18).alpha(a) });
                let col = if focused { Rgba(16, 20, 30, 255) } else { Rgba::WHITE.alpha(0.85) };
                let size = if r == 4 { 13.0 } else { 16.0 };
                text.draw(pix, if focused { Weight::SemiBold } else { Weight::Regular }, &label, size,
                          x + w / 2.0, y + KEY_H / 2.0 + size * 0.36, col.alpha(a), Align::Center);
            }
        }
        hints_at(pix, text, &[("I", "Enter"), ("II", "Cancel"), ("Start", "Done")], a);
    }
}

// --------------------------------------------------------------------------
// Dialogs
// --------------------------------------------------------------------------

pub struct Dialog {
    pub title: String,
    pub lines: Vec<String>,
    pub buttons: Vec<String>,
    pub sel: usize,
    appear: f32,
}

pub enum DialogEvent {
    Chose(usize),
    Cancel,
}

impl Dialog {
    pub fn new(title: &str, lines: &[&str], buttons: &[&str]) -> Dialog {
        Dialog {
            title: title.into(),
            lines: lines.iter().map(|s| s.to_string()).collect(),
            buttons: buttons.iter().map(|s| s.to_string()).collect(),
            // default to the last button ("No"/"Cancel") when there is a choice
            sel: 0,
            appear: 0.0,
        }
    }

    pub fn default_last(mut self) -> Dialog {
        self.sel = self.buttons.len().saturating_sub(1);
        self
    }

    fn geometry(&self) -> (f32, f32, f32, f32) {
        let w = 420.0;
        let h = 98.0 + self.lines.len() as f32 * 20.0;
        ((W as f32 - w) / 2.0, (H as f32 - h) / 2.0 - 10.0, w, h)
    }

    fn button_rect(&self, i: usize) -> (f32, f32, f32) {
        let (x, y, w, h) = self.geometry();
        let bw = 110.0;
        let total = self.buttons.len() as f32 * (bw + 10.0) - 10.0;
        (x + (w - total) / 2.0 + i as f32 * (bw + 10.0), y + h - 42.0, bw)
    }

    pub fn tick(&mut self, dt: f32) {
        self.appear = (self.appear + dt / 0.16).min(1.0);
    }

    pub fn handle(&mut self, a: Action, audio: &Audio) -> Option<DialogEvent> {
        match a {
            Action::Left if self.sel > 0 => {
                self.sel -= 1;
                tick(audio, self.sel);
            }
            Action::Right if self.sel + 1 < self.buttons.len() => {
                self.sel += 1;
                tick(audio, self.sel);
            }
            Action::Confirm => {
                confirm_sound(audio);
                return Some(DialogEvent::Chose(self.sel));
            }
            Action::Back => {
                close_sound(audio);
                return Some(DialogEvent::Cancel);
            }
            Action::Click(x, y) => {
                for i in 0..self.buttons.len() {
                    let (bx, by, bw) = self.button_rect(i);
                    if (x as f32) >= bx && (x as f32) <= bx + bw && (y as f32) >= by && (y as f32) <= by + 28.0 {
                        self.sel = i;
                        confirm_sound(audio);
                        return Some(DialogEvent::Chose(i));
                    }
                }
            }
            _ => {}
        }
        None
    }

    pub fn draw(&self, pix: &mut Pixmap, text: &mut Text) {
        let a = smooth(self.appear);
        gfx::darken(pix, 1.0 - 0.5 * a);
        let (x, y, w, h) = self.geometry();
        let y = y + (1.0 - a) * 10.0;
        fill_rounded(pix, x, y, w, h, 10.0, Rgba(12, 14, 22, 232).alpha(a));
        text.draw(pix, Weight::SemiBold, &self.title, 18.0, x + 24.0, y + 34.0, Rgba::WHITE.alpha(a), Align::Left);
        for (i, l) in self.lines.iter().enumerate() {
            text.draw(pix, Weight::Regular, l, 13.5, x + 24.0, y + 60.0 + i as f32 * 20.0, Rgba(214, 222, 234, 255).alpha(a), Align::Left);
        }
        for (i, b) in self.buttons.iter().enumerate() {
            let (bx, by, bw) = self.button_rect(i);
            let by = by + (1.0 - a) * 10.0;
            let f = i == self.sel;
            fill_rounded(pix, bx, by, bw, 28.0, 14.0,
                         if f { Rgba(255, 255, 255, 225).alpha(a) } else { Rgba(255, 255, 255, 26).alpha(a) });
            text.draw(pix, if f { Weight::SemiBold } else { Weight::Regular }, b, 13.5, bx + bw / 2.0, by + 19.0,
                      if f { Rgba(14, 18, 28, 255).alpha(a) } else { Rgba::WHITE.alpha(0.85 * a) }, Align::Center);
        }
    }
}

// --------------------------------------------------------------------------
// Notifications
// --------------------------------------------------------------------------

struct Note {
    text: String,
    icon: Option<Art>,
    age: f32,
}

#[derive(Default)]
pub struct Notifications {
    list: Vec<Note>,
    /// Recent messages, newest first, for the quick menu.
    pub history: Vec<String>,
}

const NOTE_LIFE: f32 = 4.5;

impl Notifications {
    pub fn push(&mut self, text: &str, icon: Option<Art>, audio: &Audio) {
        self.list.push(Note { text: text.into(), icon, age: 0.0 });
        self.history.insert(0, text.into());
        self.history.truncate(12);
        audio.note(SCALE[7], 0.09, Tone::Pluck);
        audio.note_after(SCALE[9], 0.09, Tone::Pluck, 0.09);
    }

    pub fn tick(&mut self, dt: f32) {
        // Only the front three age; the rest wait their turn.
        for n in self.list.iter_mut().take(3) {
            n.age += dt;
        }
        self.list.retain(|n| n.age < NOTE_LIFE);
    }

    pub fn draw(&self, pix: &mut Pixmap, text: &mut Text) {
        let mut y = 62.0;
        for n in self.list.iter().take(3) {
            let a = smooth(n.age / 0.3) * (1.0 - smooth((n.age - (NOTE_LIFE - 0.5)) / 0.5));
            let tw = text.measure(Weight::Regular, &n.text, 13.0);
            let w = tw + if n.icon.is_some() { 64.0 } else { 32.0 };
            let x = 612.0 - w + (1.0 - smooth(n.age / 0.3)) * 40.0;
            fill_rounded(pix, x, y, w, 36.0, 18.0, Rgba(10, 12, 20, 190).alpha(a));
            let mut tx = x + 16.0;
            if let Some(icon) = &n.icon {
                art::draw_tile(pix, icon, x + 10.0, y + 4.0, 28.0, 28.0, a, 0.0);
                tx += 30.0;
            }
            text.draw(pix, Weight::Regular, &n.text, 13.0, tx, y + 23.0, Rgba::WHITE.alpha(a), Align::Left);
            y += 42.0;
        }
    }
}

/// What the player last pressed a button on, so hints name the button they're
/// holding: 0 Tandem pad / unknown, 1 keyboard, 2 Xbox-style, 3 PlayStation, 4 Nintendo.
pub static GLYPHS: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

pub const GLYPHS_TANDEM: u8 = 0;
pub const GLYPHS_KEYBOARD: u8 = 1;
pub const GLYPHS_XBOX: u8 = 2;
pub const GLYPHS_PLAYSTATION: u8 = 3;
pub const GLYPHS_NINTENDO: u8 = 4;

/// The family of a controller from its name and USB vendor id.
pub fn pad_family(name: &str, vendor: Option<u16>) -> u8 {
    let n = name.to_ascii_lowercase();
    match vendor {
        Some(0x054c) => return GLYPHS_PLAYSTATION,
        Some(0x057e) => return GLYPHS_NINTENDO,
        Some(0x045e) => return GLYPHS_XBOX,
        _ => {}
    }
    if ["playstation", "dualshock", "dualsense", "ps3", "ps4", "ps5", "sony"].iter().any(|k| n.contains(k)) {
        GLYPHS_PLAYSTATION
    } else if ["nintendo", "switch", "joy-con", "pro controller", "8bitdo"].iter().any(|k| n.contains(k)) {
        GLYPHS_NINTENDO
    } else if n.contains("tandem") {
        GLYPHS_TANDEM
    } else {
        GLYPHS_XBOX // most PC pads (and Steam Input) use Xbox letters
    }
}

enum Cap {
    Text(String),
    /// PlayStation face shapes: 0 cross, 1 circle, 2 square, 3 triangle
    Shape(u8),
}

fn cap_for(key: &str) -> Cap {
    let fam = GLYPHS.load(std::sync::atomic::Ordering::Relaxed);
    let face = match key {
        "I" => Some(0),
        "II" => Some(1),
        "III" => Some(2),
        "IV" => Some(3),
        _ => None,
    };
    let t = |s: &str| Cap::Text(s.into());
    match (fam, face, key) {
        (GLYPHS_KEYBOARD, Some(i), _) => t(["Enter", "Esc", "C", "V"][i]),
        (GLYPHS_XBOX, Some(i), _) => t(["A", "B", "X", "Y"][i]),
        (GLYPHS_NINTENDO, Some(i), _) => t(["B", "A", "Y", "X"][i]),
        (GLYPHS_PLAYSTATION, Some(i), _) => Cap::Shape(i as u8),
        (GLYPHS_KEYBOARD, None, "Start") => t("Tab"),
        (GLYPHS_XBOX, None, "Start") => t("Menu"),
        (GLYPHS_PLAYSTATION, None, "Start") => t("Options"),
        (GLYPHS_NINTENDO, None, "Start") => t("+"),
        (GLYPHS_KEYBOARD, None, "Home") => t("F1"),
        _ => t(key),
    }
}

fn draw_shape(pix: &mut Pixmap, shape: u8, cx: f32, cy: f32, a: f32) {
    let col = [Rgba(60, 110, 200, 255), Rgba(210, 60, 70, 255), Rgba(200, 90, 170, 255), Rgba(40, 160, 130, 255)][shape as usize].alpha(a);
    let r = 5.0;
    match shape {
        0 => {
            gfx::line(pix, cx - r, cy - r, cx + r, cy + r, col, 1.8);
            gfx::line(pix, cx - r, cy + r, cx + r, cy - r, col, 1.8);
        }
        1 => {
            let n = 20;
            for k in 0..n {
                let (t0, t1) = (k as f32 / n as f32 * std::f32::consts::TAU, (k + 1) as f32 / n as f32 * std::f32::consts::TAU);
                gfx::line(pix, cx + r * t0.cos(), cy + r * t0.sin(), cx + r * t1.cos(), cy + r * t1.sin(), col, 1.6);
            }
        }
        2 => {
            for (x0, y0, x1, y1) in [(-r, -r, r, -r), (r, -r, r, r), (r, r, -r, r), (-r, r, -r, -r)] {
                gfx::line(pix, cx + x0 * 0.9, cy + y0 * 0.9, cx + x1 * 0.9, cy + y1 * 0.9, col, 1.6);
            }
        }
        _ => {
            let p = [(0.0, -r), (r, r * 0.75), (-r, r * 0.75)];
            for k in 0..3 {
                let (q0, q1) = (p[k], p[(k + 1) % 3]);
                gfx::line(pix, cx + q0.0, cy + q0.1, cx + q1.0, cy + q1.1, col, 1.6);
            }
        }
    }
}

/// Button hints in the bottom right.
pub fn hints_at(pix: &mut Pixmap, text: &mut Text, items: &[(&str, &str)], a: f32) {
    let mut x = 604.0;
    for (key, label) in items.iter().rev() {
        let lw = text.measure(Weight::Regular, label, 12.0);
        x -= lw;
        text.draw_shadowed(pix, Weight::Regular, label, 12.0, x, 452.0, Rgba::WHITE.alpha(0.85 * a), Align::Left);
        let cap = cap_for(key);
        let kw = match &cap {
            Cap::Text(k) => text.measure(Weight::SemiBold, k, 10.5).max(9.0) + 10.0,
            Cap::Shape(_) => 19.0,
        };
        x -= kw + 5.0;
        fill_rounded(pix, x, 437.0, kw, 19.0, 3.5, Rgba(235, 238, 242, 230).alpha(a));
        match &cap {
            Cap::Text(k) => {
                text.draw(pix, Weight::SemiBold, k, 10.5, x + kw / 2.0, 450.5, Rgba(20, 22, 26, 255).alpha(a), Align::Center);
            }
            Cap::Shape(sh) => draw_shape(pix, *sh, x + kw / 2.0, 446.5, a),
        }
        x -= 18.0;
    }
}
