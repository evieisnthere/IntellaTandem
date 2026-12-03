//! 2D drawing into the console's 640x480 framebuffer: shapes (tiny-skia),
//! text (fontdue + Inter).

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
    // Snap to whole pixels: tiny-skia's anti-aliased path for thin
    // rectangles at fractional positions can assert.
    let (x0, y0) = (x.round(), y.round());
    let (w, h) = ((x + w).round() - x0, (y + h).round() - y0);
    if let Some(r) = Rect::from_xywh(x0, y0, w.max(1.0), h.max(1.0)) {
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
