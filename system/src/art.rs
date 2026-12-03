//! Tile artwork for the home screen.
//!
//! Real content brings its own art (a game disc's box art, a CD's cover from
//! the online lookup). Everything else gets a designed illustration, drawn
//! here in the console's hi-fi style: graphite, brushed aluminium, thin silver
//! line work, small caps.

use tiny_skia::{
    Color, FilterQuality, GradientStop, LinearGradient, Paint, Pattern, Pixmap, Point, RadialGradient,
    Rect, SpreadMode, Transform,
};

use crate::gfx::{self, fill_rounded, line, rounded_rect, stroke_path, Align, Rgba, Text, Weight};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    /// Game box art (DVD case proportions).
    Portrait,
    /// Album cover.
    Square,
    /// Banners for store, system and everything else.
    Wide,
}

impl Shape {
    /// Size when focused, in framebuffer pixels.
    pub fn focused(self) -> (f32, f32) {
        match self {
            Shape::Portrait => (100.0, 140.0),
            Shape::Square => (112.0, 112.0),
            Shape::Wide => (176.0, 99.0),
        }
    }
    /// Size when not focused.
    pub fn resting(self) -> (f32, f32) {
        match self {
            Shape::Portrait => (46.0, 64.0),
            Shape::Square => (56.0, 56.0),
            Shape::Wide => (92.0, 52.0),
        }
    }
    /// Resolution the art is drawn at (2x the focused size).
    fn canvas(self) -> (u32, u32) {
        let (w, h) = self.focused();
        ((w * 2.0) as u32, (h * 2.0) as u32)
    }
}

pub struct Art {
    pub shape: Shape,
    pub pixmap: Pixmap,
    /// Dominant colour, used to tint the background when focused.
    pub tint: [u8; 3],
}

#[derive(Clone, Copy, Debug)]
pub enum Placeholder {
    NoDisc,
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
}

impl Placeholder {
    pub fn shape(self) -> Shape {
        match self {
            Placeholder::NoDisc => Shape::Portrait,
            Placeholder::EmptyCd | Placeholder::MusicLibrary => Shape::Square,
            _ => Shape::Wide,
        }
    }
}

// --------------------------------------------------------------------------
// Drawing helpers
// --------------------------------------------------------------------------

fn rgb(c: [u8; 3]) -> Color {
    Color::from_rgba8(c[0], c[1], c[2], 255)
}

fn vgradient(pix: &mut Pixmap, top: [u8; 3], bottom: [u8; 3]) {
    let (w, h) = (pix.width() as f32, pix.height() as f32);
    if let Some(shader) = LinearGradient::new(
        Point::from_xy(0.0, 0.0),
        Point::from_xy(w * 0.25, h),
        vec![GradientStop::new(0.0, rgb(top)), GradientStop::new(1.0, rgb(bottom))],
        SpreadMode::Pad,
        Transform::identity(),
    ) {
        let paint = Paint { shader, ..Default::default() };
        pix.fill_rect(Rect::from_xywh(0.0, 0.0, w, h).unwrap(), &paint, Transform::identity(), None);
    }
}

/// Fine horizontal streaks, like brushed aluminium.
fn brushed(pix: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, seed: u32) {
    let mut s = seed;
    let mut yy = y;
    while yy < y + h {
        s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let a = 4 + (s >> 27) as u8;
        line(pix, x, yy, x + w, yy, Rgba(255, 255, 255, a), 0.8);
        yy += 1.6;
    }
}

fn aluminium_panel(pix: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, r: f32) {
    if let Some(p) = rounded_rect(x, y, w, h, r) {
        if let Some(shader) = LinearGradient::new(
            Point::from_xy(x, y),
            Point::from_xy(x, y + h),
            vec![
                GradientStop::new(0.0, Color::from_rgba8(206, 210, 216, 255)),
                GradientStop::new(0.5, Color::from_rgba8(168, 172, 179, 255)),
                GradientStop::new(1.0, Color::from_rgba8(138, 142, 149, 255)),
            ],
            SpreadMode::Pad,
            Transform::identity(),
        ) {
            let paint = Paint { shader, anti_alias: true, ..Default::default() };
            pix.fill_path(&p, &paint, tiny_skia::FillRule::Winding, Transform::identity(), None);
        }
    }
    brushed(pix, x + 2.0, y + 2.0, w - 4.0, h - 4.0, (x + y) as u32);
}

fn caption(pix: &mut Pixmap, text: &mut Text, s: &str, x: f32, y: f32, size: f32, c: Rgba) {
    // Small caps feel: uppercase with generous tracking.
    let mut cx = x;
    for ch in s.chars() {
        let st = ch.to_string();
        let w = text.draw(pix, Weight::Medium, &st, size, cx, y, c, Align::Left);
        cx += w + size * 0.22;
    }
}

fn caption_width(text: &mut Text, s: &str, size: f32) -> f32 {
    s.chars().map(|ch| text.measure(Weight::Medium, &ch.to_string(), size) + size * 0.22).sum::<f32>() - size * 0.22
}

fn caption_centered(pix: &mut Pixmap, text: &mut Text, s: &str, cx: f32, y: f32, size: f32, c: Rgba) {
    let w = caption_width(text, s, size);
    caption(pix, text, s, cx - w / 2.0, y, size, c);
}

fn disc(pix: &mut Pixmap, cx: f32, cy: f32, r: f32, shine: f32) {
    // Silver CD/DVD with a faint iridescent sheen.
    if let Some(p) = gfx::circle(cx, cy, r) {
        if let Some(shader) = RadialGradient::new(
            Point::from_xy(cx - r * 0.3, cy - r * 0.35),
            Point::from_xy(cx, cy),
            r * 1.2,
            vec![
                GradientStop::new(0.0, Color::from_rgba8(236, 238, 242, 255)),
                GradientStop::new(0.55, Color::from_rgba8(176, 182, 192, 255)),
                GradientStop::new(1.0, Color::from_rgba8(120, 126, 138, 255)),
            ],
            SpreadMode::Pad,
            Transform::identity(),
        ) {
            let paint = Paint { shader, anti_alias: true, ..Default::default() };
            pix.fill_path(&p, &paint, tiny_skia::FillRule::Winding, Transform::identity(), None);
        }
    }
    let sheen = [
        Rgba(120, 170, 255, 60),
        Rgba(170, 120, 255, 50),
        Rgba(255, 150, 190, 45),
        Rgba(255, 220, 140, 45),
        Rgba(140, 230, 200, 45),
    ];
    for (i, c) in sheen.iter().enumerate() {
        let rr = r * (0.42 + i as f32 * 0.11);
        if let Some(p) = gfx::circle(cx, cy, rr) {
            stroke_path(pix, &p, c.alpha(shine), r * 0.05);
        }
    }
    for k in 0..14 {
        if let Some(p) = gfx::circle(cx, cy, r * (0.36 + k as f32 * 0.046)) {
            stroke_path(pix, &p, Rgba(255, 255, 255, 14), 0.7);
        }
    }
    if let Some(p) = gfx::circle(cx, cy, r * 0.32) {
        gfx::fill_path(pix, &p, Rgba(210, 214, 220, 255));
    }
    if let Some(p) = gfx::circle(cx, cy, r * 0.11) {
        gfx::fill_path(pix, &p, Rgba(18, 20, 24, 255));
    }
    // highlight sweep
    line(pix, cx - r * 0.75, cy - r * 0.15, cx - r * 0.2, cy - r * 0.72, Rgba(255, 255, 255, 70), r * 0.08);
}

fn led(pix: &mut Pixmap, cx: f32, cy: f32, r: f32, on: Option<Rgba>) {
    if let Some(c) = on {
        if let Some(p) = gfx::circle(cx, cy, r * 2.4) {
            gfx::fill_path(pix, &p, c.alpha(0.18));
        }
    }
    if let Some(p) = gfx::circle(cx, cy, r) {
        gfx::fill_path(pix, &p, on.unwrap_or(Rgba(40, 44, 50, 255)));
    }
}

// --------------------------------------------------------------------------
// The illustrations
// --------------------------------------------------------------------------

pub fn placeholder(which: Placeholder, text: &mut Text) -> Art {
    let shape = which.shape();
    let (w, h) = shape.canvas();
    let mut pix = Pixmap::new(w, h).expect("art pixmap");
    let (wf, hf) = (w as f32, h as f32);
    let silver = Rgba(214, 220, 228, 255);
    let dim = Rgba(150, 158, 170, 255);
    let tint;

    match which {
        Placeholder::NoDisc => {
            // An empty game case: graphite, aluminium header band, disc outline.
            vgradient(&mut pix, [44, 47, 54], [18, 20, 24]);
            aluminium_panel(&mut pix, 0.0, 0.0, wf, 46.0, 0.0);
            caption(&mut pix, text, "BAY A", 16.0, 30.0, 15.0, Rgba(40, 44, 50, 255));
            line(&mut pix, 0.0, 46.0, wf, 46.0, Rgba(0, 0, 0, 120), 2.0);
            let (cx, cy, r) = (wf / 2.0, hf * 0.55, wf * 0.36);
            for k in 0..6 {
                if let Some(p) = gfx::circle(cx, cy, r * (0.4 + k as f32 * 0.12)) {
                    stroke_path(&mut pix, &p, Rgba(255, 255, 255, 10 + k * 3), 1.0);
                }
            }
            if let Some(p) = gfx::circle(cx, cy, r) {
                stroke_path(&mut pix, &p, silver.alpha(0.55), 2.0);
            }
            if let Some(p) = gfx::circle(cx, cy, r * 0.2) {
                stroke_path(&mut pix, &p, silver.alpha(0.55), 2.0);
            }
            caption_centered(&mut pix, text, "NO DISC", cx, hf - 24.0, 13.0, dim);
            tint = [60, 66, 80];
        }
        Placeholder::InstalledGames => {
            // A shelf of game spines.
            vgradient(&mut pix, [36, 40, 48], [14, 16, 20]);
            let shades = [[64, 70, 82], [46, 52, 62], [82, 88, 100], [54, 60, 72], [70, 64, 84], [48, 56, 66]];
            for (i, s) in shades.iter().enumerate() {
                let x = 34.0 + i as f32 * 30.0;
                let hh = 118.0 + (i % 3) as f32 * 8.0;
                fill_rounded(&mut pix, x, hf - 30.0 - hh, 24.0, hh, 2.5, Rgba(s[0], s[1], s[2], 255));
                line(&mut pix, x + 5.0, hf - 22.0 - hh + 12.0, x + 19.0, hf - 22.0 - hh + 12.0, silver.alpha(0.5), 1.5);
                line(&mut pix, x + 12.0, hf - 40.0 - hh * 0.55, x + 12.0, hf - 50.0, Rgba(255, 255, 255, 30), 1.0);
            }
            fill_rounded(&mut pix, 20.0, hf - 30.0, wf - 40.0, 6.0, 2.0, Rgba(150, 156, 166, 255));
            let cw = caption_width(text, "INSTALLED", 14.0);
            caption(&mut pix, text, "INSTALLED", wf - 26.0 - cw, 40.0, 14.0, dim);
            tint = [64, 72, 92];
        }
        Placeholder::SavedData => {
            // An Intella Key save stick beside a block meter.
            vgradient(&mut pix, [38, 42, 50], [16, 18, 22]);
            aluminium_panel(&mut pix, 30.0, 70.0, 150.0, 46.0, 10.0);
            fill_rounded(&mut pix, 180.0, 80.0, 34.0, 26.0, 3.0, Rgba(196, 200, 206, 255));
            fill_rounded(&mut pix, 188.0, 86.0, 6.0, 6.0, 1.0, Rgba(40, 44, 50, 255));
            fill_rounded(&mut pix, 200.0, 86.0, 6.0, 6.0, 1.0, Rgba(40, 44, 50, 255));
            caption(&mut pix, text, "INTELLA KEY", 46.0, 99.0, 11.0, Rgba(50, 54, 60, 255));
            for i in 0..16 {
                let x = 32.0 + i as f32 * 16.5;
                fill_rounded(&mut pix, x, 146.0, 12.0, 12.0, 2.0, Rgba(255, 255, 255, 22));
            }
            caption(&mut pix, text, "16 MB FLASH", 32.0, 46.0, 13.0, dim);
            tint = [58, 66, 82];
        }
        Placeholder::EmptyCd => {
            vgradient(&mut pix, [30, 32, 40], [12, 13, 16]);
            disc(&mut pix, wf / 2.0, hf / 2.0 - 6.0, wf * 0.36, 0.9);
            caption_centered(&mut pix, text, "AUDIO CD", wf / 2.0, hf - 16.0, 12.0, dim);
            tint = [70, 72, 96];
        }
        Placeholder::MusicLibrary => {
            // A loose stack of album covers.
            vgradient(&mut pix, [34, 34, 44], [12, 12, 16]);
            let covers = [
                ([92, 60, 70], [40, 26, 34], -10.0, 30.0, 26.0),
                ([52, 84, 96], [20, 36, 46], 6.0, 62.0, 44.0),
                ([120, 104, 70], [56, 44, 26], -2.0, 100.0, 70.0),
            ];
            for (top, bottom, rot, x, y) in covers {
                let mut cover = Pixmap::new(120, 120).unwrap();
                vgradient(&mut cover, top, bottom);
                if let Some(p) = gfx::circle(84.0, 40.0, 22.0) {
                    gfx::fill_path(&mut cover, &p, Rgba(255, 255, 255, 30));
                }
                let t = Transform::from_rotate_at(rot, 60.0, 60.0).post_translate(x - 30.0, y - 30.0);
                let pat = Pattern::new(cover.as_ref(), SpreadMode::Pad, FilterQuality::Bilinear, 1.0, t);
                if let Some(p) = rounded_rect(0.0, 0.0, 120.0, 120.0, 6.0).and_then(|p| p.transform(t)) {
                    let shadow = Transform::from_translate(4.0, 6.0);
                    if let Some(sp) = p.clone().transform(shadow) {
                        gfx::fill_path(&mut pix, &sp, Rgba(0, 0, 0, 90));
                    }
                    let paint = Paint { shader: pat, anti_alias: true, ..Default::default() };
                    pix.fill_path(&p, &paint, tiny_skia::FillRule::Winding, Transform::identity(), None);
                }
            }
            tint = [80, 70, 90];
        }
        Placeholder::Store => {
            // The store banner: deep blue to violet, light streaks, wordmark.
            vgradient(&mut pix, [26, 56, 120], [44, 24, 84]);
            for i in 0..7 {
                let x = -40.0 + i as f32 * 62.0;
                line(&mut pix, x, hf + 10.0, x + 150.0, -10.0, Rgba(255, 255, 255, 10 + (i % 3) * 6), 18.0);
            }
            text.draw(&mut pix, Weight::SemiBold, "intella", 40.0, 30.0, 104.0, Rgba::WHITE, Align::Left);
            caption(&mut pix, text, "STORE", 32.0, 136.0, 18.0, Rgba(200, 214, 255, 255));
            tint = [40, 60, 130];
        }
        Placeholder::Downloads => {
            // A VFD-style transfer readout.
            vgradient(&mut pix, [26, 28, 34], [10, 11, 14]);
            fill_rounded(&mut pix, 24.0, 52.0, wf - 48.0, 76.0, 6.0, Rgba(4, 6, 8, 255));
            for i in 0..24 {
                let x = 36.0 + i as f32 * 10.6;
                fill_rounded(&mut pix, x, 96.0, 7.0, 18.0, 1.0, Rgba(150, 230, 225, 26));
            }
            text.draw(&mut pix, Weight::Regular, "IDLE", 15.0, 36.0, 82.0, Rgba(150, 230, 225, 200), Align::Left);
            text.draw(&mut pix, Weight::Regular, "0.0 KB/s", 15.0, wf - 36.0, 82.0, Rgba(150, 230, 225, 120), Align::Right);
            caption(&mut pix, text, "DOWNLOADS", 24.0, 34.0, 12.0, dim);
            tint = [40, 60, 66];
        }
        Placeholder::Network { online } => {
            // Modem front panel lights.
            vgradient(&mut pix, [36, 40, 48], [14, 16, 20]);
            aluminium_panel(&mut pix, 20.0, 56.0, wf - 40.0, 64.0, 6.0);
            let labels = ["PWR", "LINK", "ACT", "LINE"];
            for (i, l) in labels.iter().enumerate() {
                let x = 52.0 + i as f32 * 72.0;
                let on = match (i, online) {
                    (0, true) => Some(Rgba(90, 230, 120, 255)),
                    _ => None,
                };
                led(&mut pix, x, 78.0, 5.0, on);
                caption_centered(&mut pix, text, l, x, 106.0, 10.0, Rgba(50, 54, 60, 255));
            }
            caption(&mut pix, text, if online { "NOT CONNECTED" } else { "NO NETWORK HARDWARE" }, 22.0, 156.0, 11.0, dim);
            tint = [50, 62, 74];
        }
        Placeholder::Settings => {
            // A bank of faders.
            vgradient(&mut pix, [38, 42, 50], [14, 16, 20]);
            let pos = [0.35, 0.62, 0.48, 0.7, 0.3, 0.55, 0.42];
            for (i, p) in pos.iter().enumerate() {
                let x = 46.0 + i as f32 * 38.0;
                fill_rounded(&mut pix, x - 2.0, 30.0, 4.0, 120.0, 2.0, Rgba(0, 0, 0, 160));
                let y = 30.0 + 120.0 * (1.0 - p);
                aluminium_panel(&mut pix, x - 12.0, y - 7.0, 24.0, 14.0, 2.5);
                line(&mut pix, x - 8.0, y, x + 8.0, y, Rgba(40, 44, 50, 255), 1.5);
            }
            caption(&mut pix, text, "SETTINGS", 24.0, hf - 12.0, 11.0, dim);
            tint = [56, 62, 76];
        }
        Placeholder::BayB { fitted } => {
            // The module bay as seen on the fascia.
            vgradient(&mut pix, [40, 44, 52], [16, 18, 22]);
            aluminium_panel(&mut pix, 14.0, 34.0, wf - 28.0, 112.0, 4.0);
            fill_rounded(&mut pix, 34.0, 62.0, wf - 68.0, 56.0, 3.0, Rgba(28, 30, 36, 255));
            fill_rounded(&mut pix, wf / 2.0 - 40.0, 86.0, 80.0, 8.0, 2.0, Rgba(6, 6, 8, 255));
            text.draw(&mut pix, Weight::Medium, "B", 26.0, 48.0, 102.0, Rgba(200, 204, 210, 255), Align::Left);
            caption(&mut pix, text, if fitted { "MODULE FITTED" } else { "MODULE BAY · EMPTY" }, 24.0, hf - 14.0, 11.0, dim);
            tint = [60, 64, 74];
        }
        Placeholder::SystemInfo => {
            // The Tandem's front panel.
            vgradient(&mut pix, [44, 48, 58], [16, 18, 22]);
            aluminium_panel(&mut pix, 10.0, 46.0, wf - 20.0, 92.0, 4.0);
            for x in [26.0, wf / 2.0 + 6.0] {
                fill_rounded(&mut pix, x, 58.0, wf / 2.0 - 32.0, 26.0, 2.0, Rgba(10, 10, 12, 255));
            }
            text.draw(&mut pix, Weight::Medium, "A", 13.0, 34.0, 76.0, silver, Align::Left);
            text.draw(&mut pix, Weight::Medium, "B", 13.0, wf / 2.0 + 14.0, 76.0, silver, Align::Left);
            fill_rounded(&mut pix, wf / 2.0 - 52.0, 104.0, 104.0, 20.0, 2.0, Rgba(6, 8, 10, 255));
            text.draw(&mut pix, Weight::Regular, "TANDEM", 11.0, wf / 2.0, 118.5, Rgba(150, 240, 232, 255), Align::Center);
            for i in 0..4 {
                fill_rounded(&mut pix, 26.0 + i as f32 * 16.0, 108.0, 11.0, 8.0, 1.0, Rgba(30, 32, 36, 255));
            }
            led(&mut pix, wf - 36.0, 114.0, 5.0, Some(Rgba(90, 230, 120, 255)));
            tint = [64, 70, 86];
        }
        Placeholder::Creator => {
            // Code on a dark screen.
            vgradient(&mut pix, [22, 24, 30], [8, 9, 12]);
            let lines = [(0.0, 0.7), (1.0, 0.5), (1.0, 0.8), (2.0, 0.45), (1.0, 0.3), (0.0, 0.2)];
            for (i, (indent, len)) in lines.iter().enumerate() {
                let y = 40.0 + i as f32 * 20.0;
                let x = 28.0 + indent * 20.0;
                fill_rounded(&mut pix, x, y, (wf - 80.0) * len, 7.0, 3.5, Rgba(170, 180, 196, 70 + (i as u8 % 3) * 30));
            }
            fill_rounded(&mut pix, 28.0 + 0.2 * (wf - 80.0) + 6.0, 140.0, 4.0, 14.0, 1.0, Rgba(220, 226, 236, 230));
            caption(&mut pix, text, "CREATOR MODE", 24.0, hf - 12.0, 11.0, dim);
            tint = [44, 50, 64];
        }
    }
    Art { shape, pixmap: pix, tint }
}

/// Draw art into a rounded tile at (x, y) with size (w, h).
pub fn draw_tile(pix: &mut Pixmap, art: &Art, x: f32, y: f32, w: f32, h: f32, alpha: f32, focus: f32) {
    let r = 6.0 * (w / art.shape.focused().0).max(0.6);
    // shadow
    if let Some(p) = rounded_rect(x + 2.0, y + 4.0, w, h, r) {
        gfx::fill_path(pix, &p, Rgba(0, 0, 0, (70.0 * alpha) as u8));
    }
    let sx = w / art.pixmap.width() as f32;
    let sy = h / art.pixmap.height() as f32;
    let t = Transform::from_row(sx, 0.0, 0.0, sy, x, y);
    let pat = Pattern::new(art.pixmap.as_ref(), SpreadMode::Pad, FilterQuality::Bicubic, alpha, t);
    if let Some(p) = rounded_rect(x, y, w, h, r) {
        let paint = Paint { shader: pat, anti_alias: true, ..Default::default() };
        pix.fill_path(&p, &paint, tiny_skia::FillRule::Winding, Transform::identity(), None);
        if focus > 0.0 {
            stroke_path(pix, &p, Rgba(255, 255, 255, (150.0 * focus * alpha) as u8), 1.5);
        }
    }
}
