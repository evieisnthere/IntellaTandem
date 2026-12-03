//! Bakes a font into a texture atlas a game can draw text with.
//!
//! Output ("LPF1"): line height, ascent, atlas log2 width/height, then 95
//! glyph records for ' '..='~' (x, y, w, h as u16; x offset, y offset,
//! advance as f32), then the atlas as swizzled ARGB4444 (white, alpha =
//! coverage).

pub fn bake(ttf: &[u8], size: f32, slant: f32) -> Vec<u8> {
    let font = fontdue::Font::from_bytes(ttf, fontdue::FontSettings::default()).expect("font");
    let lm = font.horizontal_line_metrics(size).expect("metrics");
    // rasterize glyphs
    let glyphs: Vec<(fontdue::Metrics, Vec<u8>)> = (32u8..127).map(|c| font.rasterize(c as char, size)).collect();
    let extra = (slant * lm.new_line_size).ceil() as usize;
    // shelf-pack into the smallest power-of-two square-ish atlas
    let (mut lw, mut lh) = (7u32, 7u32);
    let place = |lw: u32, lh: u32| -> Option<Vec<(usize, usize)>> {
        let (w, h) = (1usize << lw, 1usize << lh);
        let (mut x, mut y, mut row) = (1, 1, 0);
        let mut out = Vec::new();
        for (m, _) in &glyphs {
            let gw = m.width + extra + 2;
            let gh = m.height + 2;
            if x + gw > w {
                x = 1;
                y += row;
                row = 0;
            }
            if y + gh > h {
                return None;
            }
            out.push((x, y));
            x += gw;
            row = row.max(gh);
        }
        Some(out)
    };
    let pos = loop {
        if let Some(p) = place(lw, lh) {
            break p;
        }
        if lw <= lh { lw += 1 } else { lh += 1 }
    };
    let (w, h) = (1usize << lw, 1usize << lh);
    let mut cov = vec![0u8; w * h];
    let mut out = Vec::new();
    out.extend_from_slice(b"LPF1");
    for v in [lm.new_line_size, lm.ascent] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&lw.to_le_bytes());
    out.extend_from_slice(&lh.to_le_bytes());
    for (i, (m, bmp)) in glyphs.iter().enumerate() {
        let (px, py) = pos[i];
        for y in 0..m.height {
            // slant: shift rows right towards the top
            let shift = ((m.height - y) as f32 * slant) as usize;
            for x in 0..m.width {
                cov[(py + y) * w + px + x + shift] = bmp[y * m.width + x];
            }
        }
        let gw = (m.width + extra) as u16;
        for v in [px as u16, py as u16, gw, m.height as u16] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        let yoff = lm.ascent - (m.ymin as f32 + m.height as f32);
        for v in [m.xmin as f32, yoff, m.advance_width] {
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
    let texels: Vec<u16> = cov.iter().map(|&a| lumen::tex::argb4444(255, 255, 255, a)).collect();
    for t in lumen::tex::swizzle(&texels, lw, lh) {
        out.extend_from_slice(&t.to_le_bytes());
    }
    out
}
