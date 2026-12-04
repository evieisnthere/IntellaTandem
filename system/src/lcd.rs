//! The controller's LCD as the host shows it: in a corner of the TV
//! picture, or on its own in a second window (for a second monitor).

use tiny_skia::Pixmap;

use crate::gfx::{fill_rect, fill_rounded, Rgba};
use lumen::lcd::{HEIGHT, WIDTH};

/// A reflective STN panel: grey-green glass, blue-black segments.
const GLASS: Rgba = Rgba(150, 162, 140, 255);
const SHADES: [Rgba; 4] = [GLASS, Rgba(116, 128, 112, 255), Rgba(74, 84, 80, 255), Rgba(30, 36, 40, 255)];

fn shade(frame: &[u8], x: u32, y: u32) -> u8 {
    let i = (y * WIDTH + x) as usize;
    frame.get(i / 4).map(|b| (b >> (6 - (i % 4) * 2)) & 3).unwrap_or(0)
}

/// Draws the panel (glass and segments) at (x, y), `scale` pixels per dot.
pub fn draw_panel(pix: &mut Pixmap, x: f32, y: f32, scale: f32, frame: &[u8]) {
    let (w, h) = (WIDTH as f32 * scale, HEIGHT as f32 * scale);
    fill_rect(pix, x, y, w, h, GLASS);
    // dots, with a hairline gap between them when they're big enough
    let gap = if scale >= 3.0 { 1.0 } else { 0.0 };
    for py in 0..HEIGHT {
        for px in 0..WIDTH {
            let s = shade(frame, px, py);
            if s == 0 {
                continue;
            }
            let (dx, dy) = (x + px as f32 * scale, y + py as f32 * scale);
            // the segments' faint shadow on the backing
            if scale >= 3.0 {
                fill_rect(pix, dx + 1.0, dy + 1.0, scale - gap, scale - gap, Rgba(120, 132, 114, 255));
            }
            fill_rect(pix, dx, dy, scale - gap, scale - gap, SHADES[s as usize]);
        }
    }
    // a little glare across the glass
    fill_rect(pix, x, y, w, h * 0.12, Rgba(255, 255, 255, 18));
}

/// The corner overlay on the TV picture.
pub fn draw_overlay(pix: &mut Pixmap, frame: &[u8]) {
    let scale = 2.0;
    let (w, h) = (WIDTH as f32 * scale, HEIGHT as f32 * scale);
    let (x, y) = (12.0, 480.0 - h - 20.0);
    fill_rounded(pix, x - 6.0, y - 6.0, w + 12.0, h + 12.0, 5.0, Rgba(36, 38, 44, 235));
    fill_rounded(pix, x - 3.0, y - 3.0, w + 6.0, h + 6.0, 3.0, Rgba(14, 15, 18, 255));
    draw_panel(pix, x, y, scale, frame);
}

/// The whole 640 x 480 picture for the LCD's own window: the panel set in
/// a strip of the pad's brushed faceplate.
pub fn draw_window(pix: &mut Pixmap, frame: &[u8]) {
    pix.fill(tiny_skia::Color::from_rgba8(42, 44, 50, 255));
    for i in 0..48 {
        let y = i as f32 * 10.0;
        fill_rect(pix, 0.0, y, 640.0, 1.0, Rgba(255, 255, 255, if i % 2 == 0 { 6 } else { 3 }));
    }
    let scale = 6.0;
    let (w, h) = (WIDTH as f32 * scale, HEIGHT as f32 * scale);
    let (x, y) = ((640.0 - w) / 2.0, (480.0 - h) / 2.0);
    fill_rounded(pix, x - 14.0, y - 14.0, w + 28.0, h + 28.0, 10.0, Rgba(18, 19, 22, 255));
    draw_panel(pix, x, y, scale, frame);
}
