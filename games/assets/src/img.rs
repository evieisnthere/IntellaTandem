//! Image helpers: a float RGBA canvas, noise, palette quantizing, texture
//! files, and the layout map.

use common::{Path, Section, STEP};

#[derive(Clone)]
pub struct Img {
    pub w: usize,
    pub h: usize,
    pub px: Vec<[f32; 4]>,
}

impl Img {
    pub fn new(w: usize, h: usize, c: [f32; 4]) -> Img {
        Img { w, h, px: vec![c; w * h] }
    }

    pub fn get(&self, x: usize, y: usize) -> [f32; 4] {
        self.px[(y % self.h) * self.w + x % self.w]
    }

    pub fn set(&mut self, x: i32, y: i32, c: [f32; 4]) {
        let (x, y) = (x.rem_euclid(self.w as i32) as usize, y.rem_euclid(self.h as i32) as usize);
        self.px[y * self.w + x] = c;
    }

    /// Alpha-blends `c` over the pixel (wrapping, so textures tile).
    pub fn blend(&mut self, x: i32, y: i32, c: [f32; 4]) {
        let (x, y) = (x.rem_euclid(self.w as i32) as usize, y.rem_euclid(self.h as i32) as usize);
        let d = &mut self.px[y * self.w + x];
        for k in 0..3 {
            d[k] = d[k] * (1.0 - c[3]) + c[k] * c[3];
        }
        d[3] = d[3].max(c[3]);
    }

    pub fn rect(&mut self, x0: i32, y0: i32, w: i32, h: i32, c: [f32; 4]) {
        for y in y0..y0 + h {
            for x in x0..x0 + w {
                self.blend(x, y, c);
            }
        }
    }

    pub fn map(&mut self, f: impl Fn(usize, usize, [f32; 4]) -> [f32; 4]) {
        for y in 0..self.h {
            for x in 0..self.w {
                let i = y * self.w + x;
                self.px[i] = f(x, y, self.px[i]);
            }
        }
    }

    /// Draws text with a TrueType font, `size` px, starting at (x, baseline y).
    pub fn text(&mut self, font: &fontdue::Font, s: &str, size: f32, x: f32, y: f32, c: [f32; 3], slant: f32) {
        let mut pen = x;
        for ch in s.chars() {
            let (m, bmp) = font.rasterize(ch, size);
            let top = y - m.height as f32 - m.ymin as f32;
            for gy in 0..m.height {
                let shift = ((m.height - gy) as f32 * slant) as i32;
                for gx in 0..m.width {
                    let a = bmp[gy * m.width + gx] as f32 / 255.0;
                    if a > 0.0 {
                        self.blend(pen as i32 + m.xmin + gx as i32 + shift, top as i32 + gy as i32, [c[0], c[1], c[2], a]);
                    }
                }
            }
            pen += m.advance_width;
        }
    }

    pub fn text_width(font: &fontdue::Font, s: &str, size: f32) -> f32 {
        s.chars().map(|c| font.metrics(c, size).advance_width).sum()
    }

    pub fn save_png(&self, p: &std::path::Path) {
        let f = std::fs::File::create(p).unwrap();
        let mut e = png::Encoder::new(std::io::BufWriter::new(f), self.w as u32, self.h as u32);
        e.set_color(png::ColorType::Rgba);
        e.set_depth(png::BitDepth::Eight);
        let data: Vec<u8> = self.px.iter().flat_map(|p| p.map(|v| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8)).collect();
        e.write_header().unwrap().write_image_data(&data).unwrap();
    }
}

/// Hash-based value noise, tileable with period `p`.
pub fn noise(x: f32, y: f32, p: i32, seed: u32) -> f32 {
    let h = |ix: i32, iy: i32| -> f32 {
        let (ix, iy) = (ix.rem_euclid(p), iy.rem_euclid(p));
        let mut v = (ix as u32).wrapping_mul(374761393) ^ (iy as u32).wrapping_mul(668265263) ^ seed.wrapping_mul(2246822519);
        v = (v ^ (v >> 13)).wrapping_mul(1274126177);
        (v ^ (v >> 16)) as f32 / u32::MAX as f32
    };
    let (x0, y0) = (x.floor() as i32, y.floor() as i32);
    let (fx, fy) = (x - x0 as f32, y - y0 as f32);
    let s = |t: f32| t * t * (3.0 - 2.0 * t);
    let (sx, sy) = (s(fx), s(fy));
    let a = h(x0, y0) + (h(x0 + 1, y0) - h(x0, y0)) * sx;
    let b = h(x0, y0 + 1) + (h(x0 + 1, y0 + 1) - h(x0, y0 + 1)) * sx;
    a + (b - a) * sy
}

/// Fractal noise over a `size`-pixel tile.
pub fn fbm(x: usize, y: usize, size: usize, cells: i32, seed: u32) -> f32 {
    let mut v = 0.0;
    let mut amp = 0.5;
    let mut c = cells;
    for o in 0..4 {
        let f = c as f32 / size as f32;
        v += noise(x as f32 * f, y as f32 * f, c, seed + o) * amp;
        amp *= 0.5;
        c *= 2;
    }
    v
}

fn argb(c: [f32; 4]) -> u32 {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
    b(c[3]) << 24 | b(c[0]) << 16 | b(c[1]) << 8 | b(c[2])
}

/// Reduces to a 256-colour palette (popularity over 15-bit buckets, then
/// nearest colour).
pub fn quantize(img: &Img) -> (Vec<u32>, Vec<u8>) {
    let mut buckets: std::collections::HashMap<u32, ([f32; 4], u32)> = std::collections::HashMap::new();
    for p in &img.px {
        let q = |v: f32| ((v.clamp(0.0, 1.0) * 31.0) as u32).min(31);
        let key = q(p[0]) << 15 | q(p[1]) << 10 | q(p[2]) << 5 | q(p[3]);
        let e = buckets.entry(key).or_insert(([0.0; 4], 0));
        for k in 0..4 {
            e.0[k] += p[k];
        }
        e.1 += 1;
    }
    let mut list: Vec<([f32; 4], u32)> = buckets.into_values().map(|(s, n)| (s.map(|v| v / n as f32), n)).collect();
    list.sort_by(|a, b| b.1.cmp(&a.1));
    list.truncate(256);
    let pal: Vec<[f32; 4]> = list.iter().map(|e| e.0).collect();
    let idx = img
        .px
        .iter()
        .map(|p| {
            let mut best = (f32::MAX, 0);
            for (i, c) in pal.iter().enumerate() {
                let d = (0..4).map(|k| (p[k] - c[k]).powi(2)).sum::<f32>();
                if d < best.0 {
                    best = (d, i);
                }
            }
            best.1 as u8
        })
        .collect();
    (pal.iter().map(|&c| argb(c)).collect(), idx)
}

fn log2(n: usize) -> u32 {
    n.trailing_zeros()
}

/// A paletted texture file.
pub fn pal8_file(img: &Img) -> Vec<u8> {
    let (pal, idx) = quantize(img);
    let (lw, lh) = (log2(img.w), log2(img.h));
    let mut out = common::texture_header(lumen::tex::PAL8, lw, lh, 256);
    let mut pal = pal;
    pal.resize(256, 0);
    for c in pal {
        out.extend_from_slice(&c.to_le_bytes());
    }
    out.extend_from_slice(&lumen::tex::swizzle(&idx, lw, lh));
    out
}

/// A 16-bit texture with alpha.
pub fn argb4444_file(img: &Img) -> Vec<u8> {
    let (lw, lh) = (log2(img.w), log2(img.h));
    let mut out = common::texture_header(lumen::tex::ARGB4444, lw, lh, 0);
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    let t: Vec<u16> = img.px.iter().map(|p| lumen::tex::argb4444(b(p[0]), b(p[1]), b(p[2]), b(p[3]))).collect();
    for v in lumen::tex::swizzle(&t, lw, lh) {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

/// A top-down map of the circuit and the city, for checking the layout.
pub fn map(path: &Path, sections: &[Section], out: &std::path::Path) {
    let (w, h) = (900usize, 900usize);
    let mut img = Img::new(w, h, [0.05, 0.07, 0.12, 1.0]);
    let (mut minx, mut maxx, mut minz, mut maxz) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
    for s in &path.samples {
        minx = minx.min(s.pos[0]);
        maxx = maxx.max(s.pos[0]);
        minz = minz.min(s.pos[2]);
        maxz = maxz.max(s.pos[2]);
    }
    let pad = 200.0;
    let scale = (w as f32 - 40.0) / ((maxx - minx).max(maxz - minz) + pad * 2.0);
    let to = |x: f32, z: f32| (((x - minx + pad) * scale + 20.0) as i32, ((z - minz + pad) * scale + 20.0) as i32);
    for sec in sections {
        let v = &sec.verts;
        for k in 0..v.len() / 24 {
            let f = |o: usize| f32::from_le_bytes(v[k * 24 + o..k * 24 + o + 4].try_into().unwrap());
            if f(4) > 12.0 {
                let (x, y) = to(f(0), f(8));
                img.set(x, y, [0.4, 0.45, 0.6, 1.0]);
            }
        }
    }
    for (i, s) in path.samples.iter().enumerate() {
        let c = if s.flags & common::F_TUNNEL != 0 {
            [1.0, 0.6, 0.2, 1.0]
        } else if s.flags & common::F_BOOST != 0 {
            [0.3, 1.0, 1.0, 1.0]
        } else {
            let t = (s.pos[1] / 40.0).clamp(0.0, 1.0);
            [0.9, 0.9 - t * 0.6, 0.9 - t * 0.6, 1.0]
        };
        for d in [-0.5f32, 0.0, 0.5] {
            let p = common::add(s.pos, common::mul(s.right, d * s.width));
            let (x, y) = to(p[0], p[2]);
            img.rect(x - 1, y - 1, 2, 2, c);
        }
        if i == 0 {
            let (x, y) = to(s.pos[0], s.pos[2]);
            img.rect(x - 5, y - 5, 10, 10, [0.2, 1.0, 0.3, 1.0]);
        }
    }
    let _ = STEP;
    img.save_png(out);
}
