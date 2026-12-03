//! 2D drawing into the console's 640x480 framebuffer: shapes (tiny-skia),
//! text (fontdue + Inter) and the system's vector icons.

use std::collections::HashMap;

use tiny_skia::{
    Color, FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, Rect, Shader, Stroke,
    Transform,
};

/// Native output resolution of the Tandem.
pub const W: u32 = 640;
pub const H: u32 = 480;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgba(pub u8, pub u8, pub u8, pub u8);

impl Rgba {
    pub const WHITE: Rgba = Rgba(255, 255, 255, 255);
    pub fn alpha(self, a: f32) -> Rgba {
        Rgba(self.0, self.1, self.2, (self.3 as f32 * a.clamp(0.0, 1.0)).round() as u8)
    }
    pub fn color(self) -> Color {
        Color::from_rgba8(self.0, self.1, self.2, self.3)
    }
}

pub fn paint(c: Rgba) -> Paint<'static> {
    Paint {
        shader: Shader::SolidColor(c.color()),
        anti_alias: true,
        ..Default::default()
    }
}

pub fn fill_path(pix: &mut Pixmap, path: &Path, c: Rgba) {
    pix.fill_path(path, &paint(c), FillRule::Winding, Transform::identity(), None);
}

pub fn stroke_path(pix: &mut Pixmap, path: &Path, c: Rgba, width: f32) {
    let stroke = Stroke {
        width,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Default::default()
    };
    pix.stroke_path(path, &paint(c), &stroke, Transform::identity(), None);
}

pub fn fill_rect(pix: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, c: Rgba) {
    if let Some(r) = Rect::from_xywh(x, y, w, h) {
        pix.fill_rect(r, &paint(c), Transform::identity(), None);
    }
}

pub fn rounded_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<Path> {
    let r = r.min(w / 2.0).min(h / 2.0);
    let k = 0.552_284_8 * r;
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    pb.close();
    pb.finish()
}

pub fn fill_rounded(pix: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, r: f32, c: Rgba) {
    if let Some(p) = rounded_rect(x, y, w, h, r) {
        fill_path(pix, &p, c);
    }
}

pub fn circle(cx: f32, cy: f32, r: f32) -> Option<Path> {
    PathBuilder::from_circle(cx, cy, r)
}

pub fn line(pix: &mut Pixmap, x0: f32, y0: f32, x1: f32, y1: f32, c: Rgba, width: f32) {
    let mut pb = PathBuilder::new();
    pb.move_to(x0, y0);
    pb.line_to(x1, y1);
    if let Some(p) = pb.finish() {
        stroke_path(pix, &p, c, width);
    }
}

/// Multiply every pixel by `k` (0 = black, 1 = unchanged). Used for fades.
pub fn darken(pix: &mut Pixmap, k: f32) {
    let k = (k.clamp(0.0, 1.0) * 256.0) as u32;
    if k >= 256 {
        return;
    }
    for px in pix.data_mut().chunks_exact_mut(4) {
        px[0] = ((px[0] as u32 * k) >> 8) as u8;
        px[1] = ((px[1] as u32 * k) >> 8) as u8;
        px[2] = ((px[2] as u32 * k) >> 8) as u8;
    }
}

// --------------------------------------------------------------------------
// Text
// --------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Weight {
    Light = 0,
    Regular = 1,
    Medium = 2,
    SemiBold = 3,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

pub struct Text {
    fonts: Vec<fontdue::Font>,
    cache: HashMap<(u8, char, u32), (fontdue::Metrics, Vec<u8>)>,
}

impl Text {
    pub fn new() -> Self {
        let load = |bytes: &[u8]| {
            fontdue::Font::from_bytes(bytes, fontdue::FontSettings::default())
                .expect("embedded font")
        };
        Text {
            fonts: vec![
                load(include_bytes!("../assets/fonts/Inter-Light.otf")),
                load(include_bytes!("../assets/fonts/Inter-Regular.otf")),
                load(include_bytes!("../assets/fonts/Inter-Medium.otf")),
                load(include_bytes!("../assets/fonts/Inter-SemiBold.otf")),
            ],
            cache: HashMap::new(),
        }
    }

    fn glyph(&mut self, w: Weight, ch: char, size: f32) -> &(fontdue::Metrics, Vec<u8>) {
        let fonts = &self.fonts;
        self.cache
            .entry((w as u8, ch, (size * 8.0).round() as u32))
            .or_insert_with(|| fonts[w as usize].rasterize(ch, size))
    }

    pub fn measure(&mut self, w: Weight, s: &str, size: f32) -> f32 {
        let mut x = 0.0;
        let mut prev: Option<char> = None;
        for ch in s.chars() {
            if let Some(p) = prev {
                x += self.fonts[w as usize].horizontal_kern(p, ch, size).unwrap_or(0.0);
            }
            x += self.glyph(w, ch, size).0.advance_width;
            prev = Some(ch);
        }
        x
    }

    /// Draw `s` with its baseline at `y`. Returns the drawn width.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        pix: &mut Pixmap,
        w: Weight,
        s: &str,
        size: f32,
        x: f32,
        y: f32,
        color: Rgba,
        align: Align,
    ) -> f32 {
        let width = self.measure(w, s, size);
        let mut pen = match align {
            Align::Left => x,
            Align::Center => x - width / 2.0,
            Align::Right => x - width,
        };
        let mut prev: Option<char> = None;
        let pw = pix.width() as i32;
        let ph = pix.height() as i32;
        for ch in s.chars() {
            if let Some(p) = prev {
                pen += self.fonts[w as usize].horizontal_kern(p, ch, size).unwrap_or(0.0);
            }
            let (m, bitmap) = self.glyph(w, ch, size).clone();
            let gx = (pen + m.xmin as f32).round() as i32;
            let gy = (y - (m.height as i32 + m.ymin) as f32).round() as i32;
            let data = pix.data_mut();
            for row in 0..m.height as i32 {
                let py = gy + row;
                if py < 0 || py >= ph {
                    continue;
                }
                for col in 0..m.width as i32 {
                    let px = gx + col;
                    if px < 0 || px >= pw {
                        continue;
                    }
                    let cov = bitmap[(row * m.width as i32 + col) as usize] as u32;
                    if cov == 0 {
                        continue;
                    }
                    blend(&mut data[((py * pw + px) * 4) as usize..][..4], color, cov);
                }
            }
            pen += m.advance_width;
            prev = Some(ch);
        }
        width
    }

    /// Text with a soft drop shadow, for legibility over bright backgrounds.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_shadowed(
        &mut self,
        pix: &mut Pixmap,
        w: Weight,
        s: &str,
        size: f32,
        x: f32,
        y: f32,
        color: Rgba,
        align: Align,
    ) -> f32 {
        let shadow = Rgba(0, 0, 0, (color.3 as f32 * 0.35) as u8);
        self.draw(pix, w, s, size, x + 1.0, y + 1.0, shadow, align);
        self.draw(pix, w, s, size, x, y, color, align)
    }
}

/// Blend a straight-alpha colour with coverage into a premultiplied RGBA pixel.
fn blend(dst: &mut [u8], c: Rgba, cov: u32) {
    let sa = cov * c.3 as u32 / 255;
    if sa == 0 {
        return;
    }
    let inv = 255 - sa;
    dst[0] = ((c.0 as u32 * sa + dst[0] as u32 * inv) / 255) as u8;
    dst[1] = ((c.1 as u32 * sa + dst[1] as u32 * inv) / 255) as u8;
    dst[2] = ((c.2 as u32 * sa + dst[2] as u32 * inv) / 255) as u8;
    dst[3] = (sa + dst[3] as u32 * inv / 255).min(255) as u8;
}

// --------------------------------------------------------------------------
// Icons: simple line icons drawn in a box of size `s` centred on (cx, cy)
// --------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Games,
    Music,
    Store,
    System,
    Disc,
    Library,
    Save,
    Download,
    Globe,
    Settings,
    Module,
    Info,
    Creator,
    Installed,
}

pub fn icon(pix: &mut Pixmap, which: Icon, cx: f32, cy: f32, s: f32, c: Rgba) {
    let lw = (s * 0.075).max(1.4);
    let u = s / 2.0; // half size
    let mut pb = PathBuilder::new();
    match which {
        Icon::Games => {
            if let Some(p) = rounded_rect(cx - u * 0.95, cy - u * 0.42, u * 1.9, u * 0.95, u * 0.36) {
                stroke_path(pix, &p, c, lw);
            }
            line(pix, cx - u * 0.62, cy, cx - u * 0.3, cy, c, lw);
            line(pix, cx - u * 0.46, cy - u * 0.16, cx - u * 0.46, cy + u * 0.16, c, lw);
            for (dx, dy) in [(0.38, -0.1), (0.6, 0.1)] {
                if let Some(p) = circle(cx + u * dx, cy + u * dy, u * 0.08) {
                    fill_path(pix, &p, c);
                }
            }
            return;
        }
        Icon::Music => {
            for x in [-0.42, 0.38] {
                if let Some(p) = circle(cx + u * x, cy + u * 0.48, u * 0.2) {
                    fill_path(pix, &p, c);
                }
                line(pix, cx + u * (x + 0.18), cy + u * 0.46, cx + u * (x + 0.18), cy - u * 0.55, c, lw);
            }
            line(pix, cx - u * 0.24, cy - u * 0.55, cx + u * 0.56, cy - u * 0.7, c, lw * 1.8);
            return;
        }
        Icon::Store => {
            if let Some(p) = rounded_rect(cx - u * 0.72, cy - u * 0.25, u * 1.44, u * 1.05, u * 0.12) {
                stroke_path(pix, &p, c, lw);
            }
            pb.move_to(cx - u * 0.36, cy - u * 0.25);
            pb.cubic_to(cx - u * 0.36, cy - u * 0.95, cx + u * 0.36, cy - u * 0.95, cx + u * 0.36, cy - u * 0.25);
        }
        Icon::System | Icon::Settings => {
            if which == Icon::Settings {
                for (i, k) in [0.3, 0.7, 0.45].iter().enumerate() {
                    let y = cy - u * 0.5 + i as f32 * u * 0.5;
                    line(pix, cx - u * 0.75, y, cx + u * 0.75, y, c, lw);
                    if let Some(p) = circle(cx - u * 0.75 + u * 1.5 * k, y, u * 0.14) {
                        fill_path(pix, &p, c);
                    }
                }
                return;
            }
            let teeth = 8;
            for i in 0..teeth * 4 {
                let a = i as f32 / (teeth * 4) as f32 * std::f32::consts::TAU;
                let r = if (i / 2) % 2 == 0 { u * 0.82 } else { u * 0.62 };
                let (x, y) = (cx + r * a.cos(), cy + r * a.sin());
                if i == 0 { pb.move_to(x, y) } else { pb.line_to(x, y) }
            }
            pb.close();
            if let Some(p) = circle(cx, cy, u * 0.26) {
                stroke_path(pix, &p, c, lw);
            }
        }
        Icon::Disc => {
            if let Some(p) = circle(cx, cy, u * 0.82) {
                stroke_path(pix, &p, c, lw);
            }
            if let Some(p) = circle(cx, cy, u * 0.2) {
                stroke_path(pix, &p, c, lw);
            }
            pb.move_to(cx + u * 0.12, cy - u * 0.6);
            pb.cubic_to(cx + u * 0.4, cy - u * 0.55, cx + u * 0.55, cy - u * 0.4, cx + u * 0.6, cy - u * 0.12);
        }
        Icon::Library => {
            for i in 0..3 {
                let x = cx - u * 0.7 + i as f32 * u * 0.42;
                if let Some(p) = rounded_rect(x, cy - u * 0.75, u * 0.3, u * 1.5, u * 0.06) {
                    stroke_path(pix, &p, c, lw);
                }
            }
            line(pix, cx + u * 0.55, cy + u * 0.75, cx + u * 0.85, cy - u * 0.6, c, lw);
            return;
        }
        Icon::Save | Icon::Module | Icon::Installed => {
            if let Some(p) = rounded_rect(cx - u * 0.75, cy - u * 0.75, u * 1.5, u * 1.5, u * 0.12) {
                stroke_path(pix, &p, c, lw);
            }
            match which {
                Icon::Save => {
                    if let Some(p) = rounded_rect(cx - u * 0.4, cy - u * 0.75, u * 0.8, u * 0.5, u * 0.05) {
                        stroke_path(pix, &p, c, lw);
                    }
                }
                Icon::Module => {
                    line(pix, cx - u * 0.45, cy, cx + u * 0.45, cy, c, lw);
                    line(pix, cx - u * 0.45, cy + u * 0.4, cx - u * 0.1, cy + u * 0.4, c, lw);
                }
                _ => {
                    line(pix, cx, cy - u * 0.45, cx, cy + u * 0.3, c, lw);
                    line(pix, cx - u * 0.3, cy, cx, cy + u * 0.3, c, lw);
                    line(pix, cx + u * 0.3, cy, cx, cy + u * 0.3, c, lw);
                }
            }
            return;
        }
        Icon::Download => {
            line(pix, cx, cy - u * 0.8, cx, cy + u * 0.25, c, lw);
            line(pix, cx - u * 0.4, cy - u * 0.15, cx, cy + u * 0.25, c, lw);
            line(pix, cx + u * 0.4, cy - u * 0.15, cx, cy + u * 0.25, c, lw);
            pb.move_to(cx - u * 0.75, cy + u * 0.3);
            pb.line_to(cx - u * 0.75, cy + u * 0.75);
            pb.line_to(cx + u * 0.75, cy + u * 0.75);
            pb.line_to(cx + u * 0.75, cy + u * 0.3);
        }
        Icon::Globe => {
            if let Some(p) = circle(cx, cy, u * 0.8) {
                stroke_path(pix, &p, c, lw);
            }
            if let Some(p) = PathBuilder::from_oval(Rect::from_xywh(cx - u * 0.35, cy - u * 0.8, u * 0.7, u * 1.6).unwrap()) {
                stroke_path(pix, &p, c, lw);
            }
            line(pix, cx - u * 0.8, cy, cx + u * 0.8, cy, c, lw);
            return;
        }
        Icon::Info => {
            if let Some(p) = circle(cx, cy, u * 0.8) {
                stroke_path(pix, &p, c, lw);
            }
            line(pix, cx, cy - u * 0.1, cx, cy + u * 0.42, c, lw * 1.2);
            if let Some(p) = circle(cx, cy - u * 0.38, lw * 0.75) {
                fill_path(pix, &p, c);
            }
            return;
        }
        Icon::Creator => {
            line(pix, cx - u * 0.35, cy - u * 0.5, cx - u * 0.8, cy, c, lw);
            line(pix, cx - u * 0.8, cy, cx - u * 0.35, cy + u * 0.5, c, lw);
            line(pix, cx + u * 0.35, cy - u * 0.5, cx + u * 0.8, cy, c, lw);
            line(pix, cx + u * 0.8, cy, cx + u * 0.35, cy + u * 0.5, c, lw);
            line(pix, cx + u * 0.15, cy - u * 0.65, cx - u * 0.15, cy + u * 0.65, c, lw);
            return;
        }
    }
    if let Some(p) = pb.finish() {
        stroke_path(pix, &p, c, lw);
    }
}
