//! The game's tile art for the console menus and the store: a 240 x 240
//! "box art" square, painted here rather than shipped as a file.

use std::path::Path;

use crate::img::{fbm, Img};

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

pub fn build(out: &Path, sdk: &Path) {
    let n = 480; // drawn at 2x, then halved
    let mut img = Img::new(n, n, [0.0, 0.0, 0.0, 1.0]);
    let horizon = n as f32 * 0.52;
    // the evening sky
    img.map(|_, y, _| {
        let t = y as f32 / horizon;
        let c = if t < 1.0 { mix([0.07, 0.08, 0.25], [1.0, 0.5, 0.38], t.powf(1.8)) } else { [0.05, 0.05, 0.1] };
        [c[0], c[1], c[2], 1.0]
    });
    // the sun on the horizon
    let (sx, sy) = (n as f32 * 0.62, horizon - 8.0);
    for y in 0..n {
        for x in 0..n {
            let d = ((x as f32 - sx).powi(2) + (y as f32 - sy).powi(2)).sqrt();
            let g = (1.0 - d / 170.0).max(0.0).powi(2) * 0.8 + if d < 44.0 && (y as f32) < horizon { 0.9 } else { 0.0 };
            if g > 0.0 {
                img.blend(x as i32, y as i32, [1.0, 0.85, 0.6, g.min(1.0) * 0.9]);
            }
        }
    }
    // skyline: towers with lit windows
    let mut x = 0i32;
    let mut k = 1u32;
    while x < n as i32 {
        k = k.wrapping_mul(1103515245).wrapping_add(12345);
        let w = 26 + (k >> 16) as i32 % 40;
        let near_edge = ((x as f32 / n as f32) - 0.5).abs();
        let h = (40.0 + ((k >> 8) % 170) as f32 * (0.4 + near_edge * 1.6)) as i32;
        let top = horizon as i32 - h;
        img.rect(x, top, w - 3, h, [0.06, 0.06, 0.13, 1.0]);
        for wy in (top + 6..horizon as i32 - 4).step_by(7) {
            for wx in (x + 4..x + w - 6).step_by(6) {
                if fbm(wx as usize, wy as usize, 512, 64, k) > 0.52 {
                    img.rect(wx, wy, 3, 3, [1.0, 0.82, 0.5, 0.85]);
                }
            }
        }
        x += w;
    }
    // the track: a dark road fanning towards us with neon barriers
    let vx = n as f32 * 0.5;
    for y in horizon as usize..n {
        let t = (y as f32 - horizon) / (n as f32 - horizon);
        let half = 6.0 + t * n as f32 * 0.75;
        for xx in 0..n {
            let dx = xx as f32 - vx;
            let a = dx.abs() / half;
            if a < 1.0 {
                let lane = ((dx / half * 3.0).fract().abs() < 0.03) && ((t * 30.0 / (0.2 + t)).fract() < 0.5);
                let c = if lane { [0.8, 0.8, 0.9] } else { mix([0.12, 0.11, 0.2], [0.2, 0.18, 0.28], t) };
                img.set(xx as i32, y as i32, [c[0], c[1], c[2], 1.0]);
            }
            let edge = (a - 1.0).abs();
            if edge < 0.035 {
                let (r, g, b) = if dx < 0.0 { (0.35, 0.95, 1.0) } else { (1.0, 0.35, 0.8) };
                img.blend(xx as i32, y as i32, [r, g, b, 1.0 - edge / 0.035]);
            } else if edge < 0.12 {
                let (r, g, b) = if dx < 0.0 { (0.35, 0.95, 1.0) } else { (1.0, 0.35, 0.8) };
                img.blend(xx as i32, y as i32, [r, g, b, 0.35 * (1.0 - edge / 0.12)]);
            }
        }
    }
    // the craft: a chrome arrowhead with twin engine glows
    let (cx, cy) = (n as f32 * 0.5, n as f32 * 0.8);
    let pts = [(0.0, -70.0), (95.0, 22.0), (30.0, 12.0), (0.0, 26.0), (-30.0, 12.0), (-95.0, 22.0)];
    let inside = |x: f32, y: f32| {
        let mut c = false;
        for i in 0..pts.len() {
            let (ax, ay) = pts[i];
            let (bx, by) = pts[(i + 1) % pts.len()];
            if (ay > y) != (by > y) && x < ax + (y - ay) / (by - ay) * (bx - ax) {
                c = !c;
            }
        }
        c
    };
    for y in -80..40 {
        for x in -100..100 {
            if inside(x as f32, y as f32) {
                let shade = 0.55 + 0.45 * ((x as f32 * 0.04 - y as f32 * 0.03).sin() * 0.5 + 0.5);
                let c = mix([0.55, 0.58, 0.75], [1.0, 1.0, 1.0], shade);
                img.set(cx as i32 + x, cy as i32 + y, [c[0], c[1], c[2], 1.0]);
            }
        }
    }
    for ex in [-22.0f32, 22.0] {
        for y in -40..40 {
            for x in -40..40 {
                let d = ((x * x + y * y) as f32).sqrt();
                let a = (1.0 - d / 38.0).max(0.0).powi(2);
                if a > 0.0 {
                    img.blend((cx + ex) as i32 + x, cy as i32 + 26 + y, [0.5, 0.9, 1.0, a]);
                }
            }
        }
    }
    // the title
    let font = |name: &str| fontdue::Font::from_bytes(std::fs::read(sdk.join("fonts").join(name)).expect("font"), fontdue::FontSettings::default()).unwrap();
    let orbitron = font("Orbitron.ttf");
    let rajdhani = font("Rajdhani-SemiBold.ttf");
    img.rect(0, 30, n as i32, 92, [0.02, 0.02, 0.08, 0.45]);
    let size = 56.0;
    let w = Img::text_width(&orbitron, "LUMEN PRIX", size);
    img.text(&orbitron, "LUMEN PRIX", size, (n as f32 - w) / 2.0 + 3.0, 98.0 + 3.0, [0.0, 0.0, 0.0], 0.0);
    img.text(&orbitron, "LUMEN PRIX", size, (n as f32 - w) / 2.0, 98.0, [1.0, 1.0, 1.0], 0.0);
    let w = Img::text_width(&rajdhani, "HARBOUR LOOP", 26.0);
    img.text(&rajdhani, "HARBOUR LOOP", 26.0, (n as f32 - w) / 2.0, 118.0, [0.35, 0.95, 1.0], 0.0);
    // halve
    let mut small = Img::new(n / 2, n / 2, [0.0; 4]);
    for y in 0..n / 2 {
        for x in 0..n / 2 {
            let mut c = [0.0; 4];
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let p = img.get(x * 2 + dx, y * 2 + dy);
                for j in 0..4 {
                    c[j] += p[j] * 0.25;
                }
            }
            small.set(x as i32, y as i32, c);
        }
    }
    std::fs::create_dir_all(out.join("ART")).unwrap();
    small.save_png(&out.join("ART/ICON.PNG"));
}
