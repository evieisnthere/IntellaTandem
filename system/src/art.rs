//! Item artwork for the home screen.
//!
//! Real content brings its own art (a game disc's box art, a CD's cover from
//! the online lookup) and is shown as a rounded square tile. Everything else
//! is a white line-art icon that glows softly when focused, in the manner of
//! 2006 console menus.

use tiny_skia::{
    FilterQuality, LineCap, LineJoin, Paint, Path, PathBuilder, Pattern, Pixmap, SpreadMode, Stroke,
    StrokeDash, Transform,
};

use crate::gfx::{self, rounded_rect, stroke_path, Rgba};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    /// Box or album art, shown as a rounded square tile.
    Tile,
    /// A line-art icon with no tile behind it.
    Icon,
}

impl Shape {
    /// Size when focused, in framebuffer pixels.
    pub fn focused(self) -> (f32, f32) {
        match self {
            Shape::Tile => (120.0, 120.0),
            Shape::Icon => (92.0, 92.0),
        }
    }
    /// Size when not focused.
    pub fn resting(self) -> (f32, f32) {
        match self {
            Shape::Tile => (56.0, 56.0),
            Shape::Icon => (52.0, 52.0),
        }
    }
    /// Resolution the art is drawn at (2x the focused size).
    fn canvas(self) -> u32 {
        (self.focused().0 * 2.0) as u32
    }
}

pub struct Art {
    pub shape: Shape,
    pub pixmap: Pixmap,
    /// Blurred copy of an icon, drawn behind it as a glow when focused.
    pub glow: Option<Pixmap>,
    /// Dominant colour of real art; the background leans towards it.
    pub tint: Option<[u8; 3]>,
}

#[derive(Clone, Copy, Debug)]
pub enum Placeholder {
    NoDisc,
    NoDrive,
    Busy,
    DataDisc,
    InstalledGames,
    SavedData,
    EmptyCd,
    MusicLibrary,
    Store,
    Downloads,
    Network { online: bool },
    Settings,
    BayB { fitted: bool },
    SystemInfo,
    Creator,
    Display,
    Sound,
    Clock,
    Pad,
    Hardware,
}

// --------------------------------------------------------------------------
// A pen working in icon units: (-1, -1) top left to (1, 1) bottom right
// --------------------------------------------------------------------------

struct Pen {
    c: f32,
    u: f32,
    /// Glyph scale (1 = full icon size).
    s: f32,
    lines: PathBuilder,
    dashed: PathBuilder,
    fills: PathBuilder,
}

impl Pen {
    fn new(canvas: f32) -> Pen {
        Pen {
            c: canvas / 2.0,
            // the glyph spans 64% of the canvas; the rest is room for the glow
            u: canvas * 0.32,
            s: 1.0,
            lines: PathBuilder::new(),
            dashed: PathBuilder::new(),
            fills: PathBuilder::new(),
        }
    }
    fn p(&self, x: f32, y: f32) -> (f32, f32) {
        (self.c + x * self.u * self.s, self.c + y * self.u * self.s)
    }
    fn m(&mut self, x: f32, y: f32) {
        let (x, y) = self.p(x, y);
        self.lines.move_to(x, y);
    }
    fn l(&mut self, x: f32, y: f32) {
        let (x, y) = self.p(x, y);
        self.lines.line_to(x, y);
    }
    fn cu(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let ((x1, y1), (x2, y2), (x, y)) = (self.p(x1, y1), self.p(x2, y2), self.p(x, y));
        self.lines.cubic_to(x1, y1, x2, y2, x, y);
    }
    fn close(&mut self) {
        self.lines.close();
    }
    fn seg(&mut self, x0: f32, y0: f32, x1: f32, y1: f32) {
        self.m(x0, y0);
        self.l(x1, y1);
    }
    fn circle(&mut self, x: f32, y: f32, r: f32) {
        let (x, y) = self.p(x, y);
        self.lines.push_circle(x, y, r * self.u * self.s);
    }
    fn dashed_circle(&mut self, x: f32, y: f32, r: f32) {
        let (x, y) = self.p(x, y);
        self.dashed.push_circle(x, y, r * self.u * self.s);
    }
    fn dot(&mut self, x: f32, y: f32, r: f32) {
        let (x, y) = self.p(x, y);
        self.fills.push_circle(x, y, r * self.u * self.s);
    }
    /// Arc of radius r around (x, y), angles in degrees, 0 = right, clockwise.
    fn arc(&mut self, x: f32, y: f32, r: f32, a0: f32, a1: f32) {
        let n = ((a1 - a0).abs() / 6.0).ceil().max(2.0) as usize;
        for i in 0..=n {
            let a = (a0 + (a1 - a0) * i as f32 / n as f32).to_radians();
            let (px, py) = (x + r * a.cos(), y + r * a.sin());
            if i == 0 { self.m(px, py) } else { self.l(px, py) }
        }
    }
    fn rrect(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, dashed: bool) {
        let (px, py) = self.p(x, y);
        let k = self.u * self.s;
        if let Some(path) = rounded_rect(px, py, w * k, h * k, r * k) {
            let pb = if dashed { &mut self.dashed } else { &mut self.lines };
            pb.push_path(&path);
        }
    }
    fn fill_rect(&mut self, x: f32, y: f32, w: f32, h: f32) {
        let (px, py) = self.p(x, y);
        if let Some(r) = tiny_skia::Rect::from_xywh(px, py, w * self.u * self.s, h * self.u * self.s) {
            self.fills.push_rect(r);
        }
    }
    fn finish(self, pix: &mut Pixmap) {
        let width = self.u * 0.105;
        let white = gfx::paint(Rgba::WHITE);
        let stroke = |dash: Option<StrokeDash>| Stroke {
            width,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            dash,
            ..Default::default()
        };
        let draw = |pix: &mut Pixmap, p: Option<Path>, s: Stroke| {
            if let Some(p) = p {
                pix.stroke_path(&p, &white, &s, Transform::identity(), None);
            }
        };
        draw(pix, self.lines.finish(), stroke(None));
        draw(pix, self.dashed.finish(), stroke(StrokeDash::new(vec![width * 1.6, width * 1.6], 0.0)));
        if let Some(p) = self.fills.finish() {
            pix.fill_path(&p, &white, tiny_skia::FillRule::Winding, Transform::identity(), None);
        }
    }
}

// --------------------------------------------------------------------------
// The icons
// --------------------------------------------------------------------------

fn disc(p: &mut Pen, hub: bool, sheen: bool) {
    p.circle(0.0, 0.0, 0.95);
    if hub {
        p.circle(0.0, 0.0, 0.24);
    }
    if sheen {
        p.arc(0.0, 0.0, 0.64, -75.0, -25.0);
    }
}

fn draw_icon(which: Placeholder, p: &mut Pen) {
    match which {
        Placeholder::NoDisc => {
            p.dashed_circle(0.0, 0.0, 0.95);
            p.circle(0.0, 0.0, 0.24);
        }
        Placeholder::NoDrive => {
            p.dashed_circle(0.0, 0.0, 0.95);
            p.seg(-0.62, 0.62, 0.62, -0.62);
        }
        Placeholder::Busy => {
            disc(p, true, false);
            p.arc(0.0, 0.0, 0.64, -80.0, -10.0);
            p.arc(0.0, 0.0, 0.64, 100.0, 170.0);
        }
        Placeholder::DataDisc => disc(p, true, true),
        Placeholder::EmptyCd => {
            disc(p, false, true);
            // play
            p.m(-0.2, -0.32);
            p.l(0.34, 0.0);
            p.l(-0.2, 0.32);
            p.close();
        }
        Placeholder::InstalledGames => {
            // The Tandem controller: flat top, angled grips.
            p.m(-0.58, -0.42);
            p.l(0.58, -0.42);
            p.cu(0.86, -0.42, 0.98, -0.12, 0.98, 0.24);
            p.cu(0.98, 0.56, 0.8, 0.64, 0.68, 0.5);
            p.l(0.44, 0.22);
            p.l(-0.44, 0.22);
            p.l(-0.68, 0.5);
            p.cu(-0.8, 0.64, -0.98, 0.56, -0.98, 0.24);
            p.cu(-0.98, -0.12, -0.86, -0.42, -0.58, -0.42);
            p.close();
            p.seg(-0.66, -0.08, -0.34, -0.08);
            p.seg(-0.5, -0.24, -0.5, 0.08);
            for (dx, dy) in [(0.0, -0.15), (0.15, 0.0), (0.0, 0.15), (-0.15, 0.0)] {
                p.dot(0.5 + dx, -0.08 + dy, 0.065);
            }
        }
        Placeholder::SavedData => {
            // The Intella Key.
            p.rrect(-0.92, -0.3, 1.36, 0.6, 0.16, false);
            p.rrect(0.44, -0.2, 0.46, 0.4, 0.03, false);
            p.fill_rect(0.6, -0.1, 0.1, 0.07);
            p.fill_rect(0.6, 0.03, 0.1, 0.07);
            p.dot(-0.62, 0.0, 0.07);
        }
        Placeholder::MusicLibrary => {
            p.dot(-0.46, 0.56, 0.2);
            p.dot(0.5, 0.42, 0.2);
            p.seg(-0.28, 0.54, -0.28, -0.5);
            p.seg(0.68, 0.4, 0.68, -0.64);
            let pts = [p.p(-0.3, -0.62), p.p(0.7, -0.78), p.p(0.7, -0.6), p.p(-0.3, -0.44)];
            p.fills.move_to(pts[0].0, pts[0].1);
            for q in &pts[1..] {
                p.fills.line_to(q.0, q.1);
            }
            p.fills.close();
        }
        Placeholder::Store => {
            // A shopping bag carrying the Tandem mark.
            p.m(-0.72, -0.3);
            p.l(0.72, -0.3);
            p.l(0.82, 0.88);
            p.l(-0.82, 0.88);
            p.close();
            p.m(-0.32, -0.3);
            p.cu(-0.32, -0.98, 0.32, -0.98, 0.32, -0.3);
            p.rrect(-0.27, 0.06, 0.18, 0.56, 0.04, false);
            p.rrect(0.09, 0.06, 0.18, 0.56, 0.04, false);
        }
        Placeholder::Downloads => {
            p.seg(0.0, -0.9, 0.0, 0.3);
            p.m(-0.38, -0.08);
            p.l(0.0, 0.3);
            p.l(0.38, -0.08);
            p.m(-0.86, 0.3);
            p.l(-0.86, 0.82);
            p.l(0.86, 0.82);
            p.l(0.86, 0.3);
        }
        Placeholder::Network { online } => {
            p.circle(0.0, 0.0, 0.92);
            p.m(0.0, -0.92);
            p.cu(-0.55, -0.6, -0.55, 0.6, 0.0, 0.92);
            p.cu(0.55, 0.6, 0.55, -0.6, 0.0, -0.92);
            p.seg(-0.92, 0.0, 0.92, 0.0);
            p.m(-0.78, -0.48);
            p.cu(-0.3, -0.36, 0.3, -0.36, 0.78, -0.48);
            p.m(-0.78, 0.48);
            p.cu(-0.3, 0.36, 0.3, 0.36, 0.78, 0.48);
            if !online {
                p.seg(-0.95, 0.95, 0.95, -0.95);
            }
        }
        Placeholder::Settings => {
            // A hi-fi control knob with a scale.
            p.circle(0.0, 0.0, 0.6);
            let a = (-130.0f32).to_radians();
            p.seg(0.22 * a.cos(), 0.22 * a.sin(), 0.46 * a.cos(), 0.46 * a.sin());
            for i in 0..11 {
                let t = (-225.0 + i as f32 * 27.0).to_radians();
                let (r0, r1) = (0.78, if i % 5 == 0 { 0.98 } else { 0.9 });
                p.seg(r0 * t.cos(), r0 * t.sin(), r1 * t.cos(), r1 * t.sin());
            }
        }
        Placeholder::BayB { fitted } => {
            if fitted {
                p.rrect(-0.92, -0.48, 1.84, 0.96, 0.12, false);
                p.seg(-0.6, 0.0, 0.3, 0.0);
                p.dot(0.62, 0.0, 0.08);
            } else {
                p.rrect(-0.92, -0.48, 1.84, 0.96, 0.12, true);
                p.seg(-0.24, 0.0, 0.24, 0.0);
                p.seg(0.0, -0.24, 0.0, 0.24);
            }
        }
        Placeholder::SystemInfo => {
            // The console from the front: two bays over the port row.
            p.rrect(-0.98, -0.36, 1.96, 0.72, 0.08, false);
            p.seg(-0.78, -0.12, -0.12, -0.12);
            p.seg(0.12, -0.12, 0.78, -0.12);
            for i in 0..4 {
                p.fill_rect(-0.78 + i as f32 * 0.16, 0.1, 0.1, 0.08);
            }
            p.dot(0.7, 0.14, 0.07);
            p.seg(-0.8, 0.36, -0.8, 0.46);
            p.seg(0.8, 0.36, 0.8, 0.46);
        }
        Placeholder::Display => {
            // a 2006 CRT television
            p.rrect(-0.95, -0.7, 1.9, 1.34, 0.18, false);
            p.rrect(-0.78, -0.55, 1.3, 1.04, 0.14, false);
            p.dot(0.73, -0.3, 0.06);
            p.dot(0.73, -0.08, 0.06);
            p.seg(-0.5, 0.64, -0.62, 0.86);
            p.seg(0.5, 0.64, 0.62, 0.86);
        }
        Placeholder::Sound => {
            p.m(-0.85, -0.28);
            p.l(-0.5, -0.28);
            p.l(-0.05, -0.68);
            p.l(-0.05, 0.68);
            p.l(-0.5, 0.28);
            p.l(-0.85, 0.28);
            p.close();
            p.arc(-0.05, 0.0, 0.42, -45.0, 45.0);
            p.arc(-0.05, 0.0, 0.72, -50.0, 50.0);
        }
        Placeholder::Clock => {
            p.circle(0.0, 0.0, 0.92);
            p.seg(0.0, 0.0, 0.0, -0.58);
            p.seg(0.0, 0.0, 0.4, 0.22);
            for i in 0..12 {
                let a = (i as f32 * 30.0f32).to_radians();
                let r0 = if i % 3 == 0 { 0.7 } else { 0.78 };
                p.seg(r0 * a.cos(), r0 * a.sin(), 0.84 * a.cos(), 0.84 * a.sin());
            }
        }
        Placeholder::Pad => {
            // controller from the front, with its LCD
            p.m(-0.58, -0.42);
            p.l(0.58, -0.42);
            p.cu(0.86, -0.42, 0.98, -0.12, 0.98, 0.24);
            p.cu(0.98, 0.56, 0.8, 0.64, 0.68, 0.5);
            p.l(0.44, 0.22);
            p.l(-0.44, 0.22);
            p.l(-0.68, 0.5);
            p.cu(-0.8, 0.64, -0.98, 0.56, -0.98, 0.24);
            p.cu(-0.98, -0.12, -0.86, -0.42, -0.58, -0.42);
            p.close();
            p.rrect(-0.22, -0.3, 0.44, 0.26, 0.04, false);
            p.circle(-0.52, -0.06, 0.13);
            p.circle(0.52, -0.06, 0.13);
            p.seg(-0.6, -0.62, -0.3, -0.62);
            p.seg(0.3, -0.62, 0.6, -0.62);
        }
        Placeholder::Hardware => {
            // the console seen from above at an angle: a flat deck
            p.m(-0.95, -0.05);
            p.l(-0.55, -0.45);
            p.l(0.95, -0.45);
            p.l(0.95, 0.12);
            p.l(0.55, 0.52);
            p.l(-0.95, 0.52);
            p.close();
            p.m(-0.95, -0.05);
            p.l(0.55, -0.05);
            p.l(0.95, -0.45);
            p.seg(0.55, -0.05, 0.55, 0.52);
            p.seg(-0.8, 0.16, -0.25, 0.16);
            p.seg(-0.1, 0.16, 0.42, 0.16);
            p.dot(0.38, 0.38, 0.05);
        }
        Placeholder::Creator => {
            p.m(-0.38, -0.56);
            p.l(-0.92, 0.0);
            p.l(-0.38, 0.56);
            p.m(0.38, -0.56);
            p.l(0.92, 0.0);
            p.l(0.38, 0.56);
            p.seg(0.16, -0.72, -0.16, 0.72);
        }
    }
}

/// Box blur the alpha channel three times (close to a Gaussian) and return it
/// as premultiplied white.
fn glow_of(src: &Pixmap, radius: usize) -> Pixmap {
    let (w, h) = (src.width() as usize, src.height() as usize);
    let mut a: Vec<f32> = src.data().chunks(4).map(|p| p[3] as f32).collect();
    let mut tmp = vec![0.0; a.len()];
    let pass = |src: &[f32], dst: &mut [f32], horizontal: bool| {
        let (n, m) = if horizontal { (h, w) } else { (w, h) };
        let k = 1.0 / (2 * radius + 1) as f32;
        for line in 0..n {
            let idx = |i: usize| if horizontal { line * w + i } else { i * w + line };
            let mut sum = 0.0;
            for i in 0..=radius.min(m - 1) {
                sum += src[idx(i)];
            }
            for i in 0..m {
                dst[idx(i)] = sum * k;
                if i + radius + 1 < m {
                    sum += src[idx(i + radius + 1)];
                }
                if i >= radius {
                    sum -= src[idx(i - radius)];
                }
            }
        }
    };
    for _ in 0..3 {
        pass(&a, &mut tmp, true);
        pass(&tmp, &mut a, false);
    }
    let mut out = Pixmap::new(w as u32, h as u32).expect("glow pixmap");
    for (px, v) in out.data_mut().chunks_mut(4).zip(a) {
        let v = (v * 2.2).min(255.0) as u8;
        px.copy_from_slice(&[v, v, v, v]);
    }
    out
}

fn draw_avatar(which: u8, p: &mut Pen) {
    match which % 8 {
        0 => {
            // an anti-grav racer from above
            p.m(0.0, -0.9);
            p.l(0.55, 0.6);
            p.l(0.2, 0.45);
            p.l(0.0, 0.75);
            p.l(-0.2, 0.45);
            p.l(-0.55, 0.6);
            p.close();
            p.seg(0.0, -0.35, 0.0, 0.2);
        }
        1 => {
            for i in 0..=10 {
                let a = (-90.0 + i as f32 * 36.0f32).to_radians();
                let r = if i % 2 == 0 { 0.92 } else { 0.4 };
                if i == 0 { p.m(r * a.cos(), r * a.sin() + 0.08) } else { p.l(r * a.cos(), r * a.sin() + 0.08) }
            }
        }
        2 => {
            p.dot(-0.22, 0.52, 0.24);
            p.seg(0.0, 0.48, 0.0, -0.82);
            p.m(0.0, -0.82);
            p.cu(0.3, -0.6, 0.55, -0.4, 0.38, -0.05);
        }
        3 => {
            for dy in [-0.3f32, 0.3] {
                for i in 0..=24 {
                    let x = -0.95 + i as f32 / 24.0 * 1.9;
                    let y = dy + 0.28 * (x * 3.3 + dy * 4.0).sin();
                    if i == 0 { p.m(x, y) } else { p.l(x, y) }
                }
            }
        }
        4 => {
            p.circle(0.0, 0.0, 0.5);
            let rot = (-20.0f32).to_radians();
            for i in 0..=40 {
                let t = std::f32::consts::PI * (0.08 + 0.84 * i as f32 / 40.0);
                let (x, y) = (0.98 * t.cos(), 0.3 * t.sin());
                let (rx, ry) = (x * rot.cos() - y * rot.sin(), x * rot.sin() + y * rot.cos());
                if i == 0 { p.m(rx, ry) } else { p.l(rx, ry) }
            }
        }
        5 => {
            p.m(0.15, -0.9);
            p.l(-0.45, 0.1);
            p.l(0.0, 0.1);
            p.l(-0.15, 0.9);
            p.l(0.45, -0.15);
            p.l(0.0, -0.15);
            p.close();
        }
        6 => {
            p.m(-0.62, -0.05);
            p.l(-0.62, -0.82);
            p.l(-0.24, -0.46);
            p.l(0.24, -0.46);
            p.l(0.62, -0.82);
            p.l(0.62, -0.05);
            p.cu(0.62, 0.72, -0.62, 0.72, -0.62, -0.05);
            p.close();
            p.dot(-0.24, 0.0, 0.07);
            p.dot(0.24, 0.0, 0.07);
            p.seg(-0.08, 0.22, 0.0, 0.28);
            p.seg(0.08, 0.22, 0.0, 0.28);
        }
        _ => {
            p.m(-0.62, 0.72);
            p.cu(-0.72, -0.3, 0.2, -0.8, 0.82, -0.82);
            p.cu(0.82, 0.0, 0.2, 0.76, -0.62, 0.72);
            p.close();
            p.seg(-0.62, 0.72, 0.36, -0.36);
        }
    }
}

/// A profile's avatar: a line-art glyph inside a ring of the profile colour.
pub fn avatar(which: u8, rgb: [u8; 3]) -> Art {
    let shape = Shape::Icon;
    let size = shape.canvas();
    let mut pix = Pixmap::new(size, size).expect("avatar pixmap");
    let c = size as f32 / 2.0;
    let ring = size as f32 * 0.4;
    if let Some(p) = gfx::circle(c, c, ring) {
        gfx::fill_path(&mut pix, &p, Rgba(rgb[0], rgb[1], rgb[2], 70));
        stroke_path(&mut pix, &p, Rgba(rgb[0], rgb[1], rgb[2], 255), size as f32 * 0.03);
    }
    let mut pen = Pen::new(size as f32);
    pen.s = 0.62;
    draw_avatar(which, &mut pen);
    pen.finish(&mut pix);
    let glow = glow_of(&pix, (size / 40) as usize);
    Art { shape, pixmap: pix, glow: Some(glow), tint: None }
}

pub fn placeholder(which: Placeholder) -> Art {
    let shape = Shape::Icon;
    let size = shape.canvas();
    let mut pix = Pixmap::new(size, size).expect("art pixmap");
    let mut pen = Pen::new(size as f32);
    draw_icon(which, &mut pen);
    pen.finish(&mut pix);
    // a tight halo plus a wide, faint bloom
    let mut glow = glow_of(&pix, (size / 40) as usize);
    let wide = glow_of(&pix, (size / 14) as usize);
    for (g, w) in glow.data_mut().chunks_mut(4).zip(wide.data().chunks(4)) {
        let v = (g[3] as f32 * 0.55 + w[3] as f32 * 0.3).min(255.0) as u8;
        g.copy_from_slice(&[v, v, v, v]);
    }
    Art { shape, pixmap: pix, glow: Some(glow), tint: None }
}

fn draw_image(pix: &mut Pixmap, img: &Pixmap, x: f32, y: f32, w: f32, h: f32, alpha: f32) {
    let t = Transform::from_row(w / img.width() as f32, 0.0, 0.0, h / img.height() as f32, x, y);
    let pat = Pattern::new(img.as_ref(), SpreadMode::Pad, FilterQuality::Bicubic, alpha, t);
    let paint = Paint { shader: pat, anti_alias: true, ..Default::default() };
    if let Some(r) = tiny_skia::Rect::from_xywh(x, y, w, h) {
        pix.fill_rect(r, &paint, Transform::identity(), None);
    }
}

/// Draw art at (x, y) with size (w, h). `focus` (0..1) brings up an icon's
/// glow or a tile's outline.
pub fn draw_tile(pix: &mut Pixmap, art: &Art, x: f32, y: f32, w: f32, h: f32, alpha: f32, focus: f32) {
    if art.shape == Shape::Icon {
        if let Some(g) = &art.glow {
            if focus > 0.01 {
                draw_image(pix, g, x, y, w, h, (alpha * focus * 0.55).min(1.0));
            }
        }
        draw_image(pix, &art.pixmap, x, y, w, h, alpha);
        return;
    }
    let r = 6.0 * (w / art.shape.focused().0).max(0.6);
    if let Some(p) = rounded_rect(x + 2.0, y + 4.0, w, h, r) {
        gfx::fill_path(pix, &p, Rgba(0, 0, 0, (70.0 * alpha) as u8));
    }
    let t = Transform::from_row(w / art.pixmap.width() as f32, 0.0, 0.0, h / art.pixmap.height() as f32, x, y);
    let pat = Pattern::new(art.pixmap.as_ref(), SpreadMode::Pad, FilterQuality::Bicubic, alpha, t);
    if let Some(p) = rounded_rect(x, y, w, h, r) {
        let paint = Paint { shader: pat, anti_alias: true, ..Default::default() };
        pix.fill_path(&p, &paint, tiny_skia::FillRule::Winding, Transform::identity(), None);
        if focus > 0.0 {
            stroke_path(pix, &p, Rgba(255, 255, 255, (150.0 * focus * alpha) as u8), 1.5);
        }
    }
}

/// Real content's art (box art, album covers) as a menu tile, with its
/// dominant colour for the background tint.
pub fn tile(img: &Pixmap) -> Art {
    let size = Shape::Tile.canvas();
    let mut pix = Pixmap::new(size, size).expect("art pixmap");
    draw_image(&mut pix, img, 0.0, 0.0, size as f32, size as f32, 1.0);
    // average colour, weighted towards the saturated parts
    let (mut acc, mut wsum) = ([0.0f32; 3], 0.0f32);
    for p in img.pixels().iter().step_by(7) {
        let c = p.demultiply();
        let (r, g, b) = (c.red() as f32, c.green() as f32, c.blue() as f32);
        let sat = r.max(g).max(b) - r.min(g).min(b) + 8.0;
        acc[0] += r * sat;
        acc[1] += g * sat;
        acc[2] += b * sat;
        wsum += sat;
    }
    let tint = (wsum > 0.0).then(|| acc.map(|v| (v / wsum).min(255.0) as u8));
    Art { shape: Shape::Tile, pixmap: pix, glow: None, tint }
}
