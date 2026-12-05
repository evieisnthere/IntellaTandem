//! PIP: Inside the Tandem's disc: textures painted here, fonts, five music
//! loops (one per area, streamed as ADPCM) and the sound effects.

use std::f32::consts::TAU;
use std::path::Path;

use crate::img::{argb4444_file, fbm, pal8_file, Img};
use crate::write_lz;

pub(crate) fn font(sdk: &Path, name: &str) -> fontdue::Font {
    let bytes = std::fs::read(sdk.join("fonts").join(name)).expect("font");
    fontdue::Font::from_bytes(bytes, fontdue::FontSettings::default()).expect("font")
}

pub fn build(out: &Path, sdk: &Path) {
    textures(out, sdk);
    music(out);
    sfx(out);
    cover(out, sdk);
}

// ---------------------------------------------------------------- textures

fn textures(out: &Path, sdk: &Path) {
    let audiowide = font(sdk, "Audiowide-Regular.ttf");
    let mono = font(sdk, "ShareTechMono-Regular.ttf");
    let preview = out.join("../preview");
    let _ = std::fs::create_dir_all(&preview);
    let save = |name: &str, img: &Img, alpha: bool| {
        let data = if alpha { argb4444_file(img) } else { pal8_file(img) };
        write_lz(out, &format!("TEX/{}.LZ", name.to_uppercase()), &data);
        img.save_png(&preview.join(format!("{}.png", name)));
    };

    // Mainboard: green solder mask, copper traces, vias and gold pads.
    let mut pcb = Img::new(256, 256, [0.0; 4]);
    pcb.map(|x, y, _| {
        let n = fbm(x, y, 256, 16, 21) * 0.06 + fbm(x, y, 256, 64, 22) * 0.03;
        [0.04 + n, 0.28 + n * 1.5, 0.16 + n, 1.0]
    });
    let trace = [0.12, 0.5, 0.26, 1.0];
    let mut k = 77u32;
    let mut rnd = move || {
        k = k.wrapping_mul(1103515245).wrapping_add(12345);
        (k >> 16) as i32
    };
    // straight bundles that wrap so the texture tiles
    for i in 0..10 {
        let y0 = 8 + i * 24 + rnd() % 8;
        for j in 0..3 {
            pcb.rect(0, y0 + j * 5, 256, 2, trace);
        }
    }
    for i in 0..7 {
        let x0 = 12 + i * 36 + rnd() % 10;
        for j in 0..2 {
            pcb.rect(x0 + j * 5, 0, 2, 256, trace);
        }
    }
    // diagonal jogs
    for _ in 0..14 {
        let (x0, y0) = (rnd() % 256, rnd() % 256);
        for d in 0..20 {
            pcb.rect(x0 + d, y0 + d, 2, 2, trace);
        }
    }
    // vias and pads
    for _ in 0..60 {
        let (x0, y0) = (rnd() % 256, rnd() % 256);
        for dy in -3i32..=3 {
            for dx in -3i32..=3 {
                let d = dx * dx + dy * dy;
                if d <= 9 {
                    pcb.blend(x0 + dx, y0 + dy, if d <= 2 { [0.05, 0.08, 0.06, 1.0] } else { [0.85, 0.7, 0.35, 1.0] });
                }
            }
        }
    }
    for _ in 0..10 {
        let (x0, y0) = (rnd() % 256, rnd() % 256);
        for p in 0..6 {
            pcb.rect(x0 + p * 6, y0, 4, 9, [0.88, 0.75, 0.4, 1.0]);
        }
    }
    // white silkscreen marks
    for _ in 0..8 {
        let (x0, y0) = (rnd() % 256, rnd() % 256);
        pcb.rect(x0, y0, 22, 1, [0.9, 0.95, 0.9, 0.8]);
        pcb.rect(x0, y0 + 12, 22, 1, [0.9, 0.95, 0.9, 0.8]);
        pcb.rect(x0, y0, 1, 13, [0.9, 0.95, 0.9, 0.8]);
        pcb.rect(x0 + 21, y0, 1, 13, [0.9, 0.95, 0.9, 0.8]);
    }
    save("pcb", &pcb, false);

    // Chip tops: four 128x128 cells, one per zone.
    let mut chip = Img::new(256, 256, [0.0; 4]);
    chip.map(|x, y, _| {
        let n = fbm(x, y, 256, 32, 23) * 0.05;
        let g = 0.09 + n;
        [g, g, g * 1.1, 1.0]
    });
    let labels = [("C7", "INTELLA CPU"), ("LUMEN", "GRAPHICS"), ("BAY A", "DRIVE CTRL"), ("PAD", "I/O PORT")];
    for (i, (big, small)) in labels.iter().enumerate() {
        let (cx, cy) = ((i % 2) as i32 * 128, (i / 2) as i32 * 128);
        chip.rect(cx, cy, 128, 2, [0.25, 0.25, 0.28, 1.0]);
        chip.rect(cx, cy, 2, 128, [0.25, 0.25, 0.28, 1.0]);
        // pin-1 dot
        for dy in -4i32..=4 {
            for dx in -4i32..=4 {
                if dx * dx + dy * dy <= 16 {
                    chip.blend(cx + 16 + dx, cy + 16 + dy, [0.22, 0.22, 0.25, 1.0]);
                }
            }
        }
        let size = if big.len() > 3 { 26.0 } else { 40.0 };
        let tw = Img::text_width(&audiowide, big, size);
        chip.text(&audiowide, big, size, cx as f32 + 64.0 - tw / 2.0, cy as f32 + 72.0, [0.85, 0.86, 0.9], 0.0);
        let tw = Img::text_width(&mono, small, 13.0);
        chip.text(&mono, small, 13.0, cx as f32 + 64.0 - tw / 2.0, cy as f32 + 96.0, [0.6, 0.62, 0.66], 0.0);
        chip.text(&mono, "2003", 11.0, cx as f32 + 84.0, cy as f32 + 118.0, [0.45, 0.46, 0.5], 0.0);
    }
    save("chip", &chip, false);

    // Brushed aluminium.
    let mut metal = Img::new(64, 64, [0.0; 4]);
    metal.map(|x, y, _| {
        let n = fbm(x * 8, y / 2, 512, 64, 24) * 0.12 + fbm(x, y, 64, 8, 25) * 0.05;
        let g = 0.68 + n;
        [g, g * 1.01, g * 1.04, 1.0]
    });
    save("metal", &metal, false);

    // White plastic panels with seams and screws (tinted per object).
    let mut panel = Img::new(128, 128, [0.0; 4]);
    panel.map(|x, y, _| {
        let g = 0.9 + fbm(x, y, 128, 8, 26) * 0.05;
        [g, g, g, 1.0]
    });
    for k in [0, 64] {
        panel.rect(k, 0, 1, 128, [0.45, 0.45, 0.5, 1.0]);
        panel.rect(0, k, 128, 1, [0.45, 0.45, 0.5, 1.0]);
        panel.rect(k + 1, 0, 1, 128, [1.0, 1.0, 1.0, 0.6]);
    }
    for (sx, sy) in [(6, 6), (58, 6), (6, 58), (58, 58), (70, 70), (122, 70), (70, 122), (122, 122)] {
        for dy in -2i32..=2 {
            for dx in -2i32..=2 {
                if dx * dx + dy * dy <= 4 {
                    panel.blend(sx + dx, sy + dy, [0.55, 0.55, 0.6, 1.0]);
                }
            }
        }
    }
    save("panel", &panel, false);

    // A pixel tile: bevelled square (tinted per tile).
    let mut tile = Img::new(32, 32, [0.0; 4]);
    tile.map(|x, y, _| {
        let e = x.min(y).min(31 - x).min(31 - y);
        let g = match e {
            0 => 0.35,
            1 | 2 => {
                if x < y {
                    0.7
                } else {
                    1.0
                }
            }
            _ => 0.88,
        };
        [g, g, g, 1.0]
    });
    save("tile", &tile, false);

    // The disc's playing surface seen from above (polar mapped by uv).
    let mut disc = Img::new(256, 256, [0.0; 4]);
    disc.map(|x, y, _| {
        let (u, v) = (x as f32 / 127.5 - 1.0, y as f32 / 127.5 - 1.0);
        let r = (u * u + v * v).sqrt();
        let a = v.atan2(u);
        if r > 1.0 {
            return [0.1, 0.1, 0.12, 1.0];
        }
        if r < 0.16 {
            return [0.75, 0.77, 0.8, 1.0];
        }
        if r < 0.3 {
            // clear hub with the label ring
            let g = 0.55 + 0.1 * (r * 60.0).sin();
            return [g, g, g + 0.05, 1.0];
        }
        // rainbow sheen that turns with the angle, data tracks as fine rings
        let h = (a * 2.0 / TAU + r * 1.5).fract();
        let rb = [
            0.5 + 0.5 * (TAU * h).cos(),
            0.5 + 0.5 * (TAU * (h - 0.33)).cos(),
            0.5 + 0.5 * (TAU * (h - 0.66)).cos(),
        ];
        let sheen = 0.25 + 0.3 * (a * 2.0).cos().abs();
        let rings = 0.92 + 0.08 * (r * 220.0).sin();
        let base = 0.72;
        [(base + rb[0] * sheen) * rings * 0.8, (base + rb[1] * sheen) * rings * 0.8, (base + rb[2] * sheen) * rings * 0.85, 1.0]
    });
    save("disc", &disc, false);

    // Hazard stripes.
    let mut stripes = Img::new(64, 64, [0.0; 4]);
    stripes.map(|x, y, _| if ((x + y) / 16) % 2 == 0 { [1.0, 0.8, 0.1, 1.0] } else { [0.08, 0.08, 0.1, 1.0] });
    save("stripes", &stripes, false);

    // Pip's visor: four expressions (open, blink, happy, ouch), 64x64 each.
    let mut face = Img::new(256, 64, [0.02, 0.04, 0.08, 1.0]);
    face.map(|x, y, c| {
        // glassy gradient
        let g = 0.06 + (1.0 - y as f32 / 64.0) * 0.08 + if (x % 64) as i32 - (y as i32) > 30 && (x % 64) < 50 { 0.03 } else { 0.0 };
        [c[0] + g * 0.6, c[1] + g * 0.8, c[2] + g * 1.2, 1.0]
    });
    let eye = [0.35, 0.95, 1.0, 1.0];
    for cell in 0..4 {
        let ox = cell * 64;
        for (ex, ey) in [(20, 30), (44, 30)] {
            match cell {
                0 => {
                    // round eyes with a highlight
                    for dy in -9i32..=9 {
                        for dx in -6i32..=6 {
                            if (dx * dx) as f32 / 36.0 + (dy * dy) as f32 / 81.0 <= 1.0 {
                                face.set(ox + ex + dx, ey + dy, eye);
                            }
                        }
                    }
                    face.rect(ox + ex - 3, ey - 6, 3, 4, [1.0, 1.0, 1.0, 1.0]);
                }
                1 => face.rect(ox + ex - 6, ey, 13, 3, eye),
                2 => {
                    // ^ ^
                    for d in 0..7 {
                        face.rect(ox + ex - 7 + d, ey + 2 - d, 3, 3, eye);
                        face.rect(ox + ex + d, ey - 5 + d, 3, 3, eye);
                    }
                }
                _ => {
                    // x x in amber
                    for d in -5i32..=5 {
                        face.rect(ox + ex + d, ey + d, 3, 3, [1.0, 0.6, 0.2, 1.0]);
                        face.rect(ox + ex + d, ey - d, 3, 3, [1.0, 0.6, 0.2, 1.0]);
                    }
                }
            }
        }
        // a little mouth light
        if cell == 2 {
            face.rect(ox + 28, 46, 8, 3, eye);
        }
    }
    save("face", &face, false);

    // Chrome environment: the inside of the console, teal light from the
    // vents above, warm board light below.
    let mut env = Img::new(128, 128, [0.0; 4]);
    env.map(|x, y, _| {
        let (u, v) = (x as f32 / 63.5 - 1.0, y as f32 / 63.5 - 1.0);
        if u * u + v * v > 1.0 {
            return [0.1, 0.12, 0.14, 1.0];
        }
        let up = -v;
        let c = if up > 0.0 {
            let t = up.powf(0.7);
            let vents = if ((u * 9.0).fract() < 0.5) && up > 0.55 { 0.25 } else { 0.0 };
            [0.5 - 0.3 * t + vents, 0.75 - 0.25 * t + vents, 0.85 - 0.1 * t + vents]
        } else {
            let t = (-up).powf(0.5);
            [0.25 * (1.0 - t) + 0.05, 0.45 * (1.0 - t) + 0.15, 0.25 * (1.0 - t) + 0.08]
        };
        let sun = (-(((u + 0.4).powi(2) + (v + 0.35).powi(2)) * 40.0)).exp();
        [c[0] + sun, c[1] + sun, c[2] + sun * 0.9, 1.0]
    });
    save("env", &env, false);

    // Sprites (alpha): glow, ring, shadow, bit sparkle.
    let mut glow = Img::new(32, 32, [0.0; 4]);
    glow.map(|x, y, _| {
        let d = (((x as f32 - 15.5) / 16.0).powi(2) + ((y as f32 - 15.5) / 16.0).powi(2)).sqrt();
        [1.0, 1.0, 1.0, (1.0 - d).max(0.0).powf(2.0)]
    });
    save("glow", &glow, true);
    let mut ring = Img::new(64, 64, [0.0; 4]);
    ring.map(|x, y, _| {
        let d = (((x as f32 - 31.5) / 32.0).powi(2) + ((y as f32 - 31.5) / 32.0).powi(2)).sqrt();
        let a = (1.0 - ((d - 0.8) / 0.15).abs()).max(0.0);
        [1.0, 1.0, 1.0, a]
    });
    save("ring", &ring, true);
    let mut shadow = Img::new(32, 32, [0.0; 4]);
    shadow.map(|x, y, _| {
        let d = (((x as f32 - 15.5) / 16.0).powi(2) + ((y as f32 - 15.5) / 16.0).powi(2)).sqrt();
        let g = 1.0 - 0.6 * (1.0 - d).clamp(0.0, 1.0).powf(0.7);
        [g, g, g, 1.0]
    });
    save("shadow", &shadow, false);
    let mut star = Img::new(32, 32, [0.0; 4]);
    star.map(|x, y, _| {
        let (dx, dy) = ((x as f32 - 15.5).abs() / 16.0, (y as f32 - 15.5).abs() / 16.0);
        let a = (1.0 - (dx * dy * 40.0 + (dx * dx + dy * dy).sqrt() * 0.9)).max(0.0).min(1.0);
        [1.0, 1.0, 1.0, a]
    });
    save("star", &star, true);

    // Fonts.
    for (name, file, size, slant) in [
        ("HUD", "Audiowide-Regular.ttf", 24.0, 0.0),
        ("BIG", "Audiowide-Regular.ttf", 60.0, 0.0),
        ("SMALL", "Rajdhani-SemiBold.ttf", 18.0, 0.0),
    ] {
        let ttf = std::fs::read(sdk.join("fonts").join(file)).expect("font");
        write_lz(out, &format!("FONT/{}.LZ", name), &tandem_sdk::font::bake(&ttf, size, slant));
    }
}

// ---------------------------------------------------------------- music

pub const RATE: u32 = 22_050;
const CHUNK_SAMPLES: usize = 1024 * 64;
const CHUNKS: usize = 16;
const SAMPLES: usize = CHUNKS * CHUNK_SAMPLES;

pub(crate) struct Rng(pub u32);
impl Rng {
    pub fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 as f32 / u32::MAX as f32 * 2.0 - 1.0
    }
}

pub(crate) fn hz(midi: f32) -> f32 {
    440.0 * 2f32.powf((midi - 69.0) / 12.0)
}

fn saw(ph: f32) -> f32 {
    2.0 * ph.fract() - 1.0
}

pub(crate) fn square(ph: f32, pw: f32) -> f32 {
    if ph.fract() < pw {
        1.0
    } else {
        -1.0
    }
}

fn tri(ph: f32) -> f32 {
    let x = ph.fract();
    4.0 * (x - 0.5).abs() - 1.0
}

pub(crate) struct Lp(pub f32);
impl Lp {
    pub fn run(&mut self, x: f32, cut: f32) -> f32 {
        let a = 1.0 - (-TAU * cut / RATE as f32).exp();
        self.0 += (x - self.0) * a;
        self.0
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Lead {
    /// Soft square, chiptune.
    Chip,
    /// Bell-ish FM.
    Bell,
    /// Warm saw through a filter.
    Saw,
}

pub(crate) struct Song {
    pub name: &'static str,
    pub bars: usize,
    /// Root (bass midi) and three chord tones per bar of the progression.
    pub chords: &'static [(f32, [f32; 3])],
    /// Lead, one note per 8th (0 = rest), cycled.
    pub lead: &'static [f32],
    pub lead_kind: Lead,
    /// Swing amount for 16ths (0 = straight).
    pub swing: f32,
    /// Clock ticks on every 16th (the CPU zone).
    pub ticks: bool,
    /// Four-on-the-floor kick, or a broken pattern.
    pub four: bool,
    pub arp: bool,
}

const HUB: Song = Song {
    name: "MAINBOARD",
    bars: 20,
    chords: &[(41.0, [57.0, 60.0, 64.0]), (43.0, [55.0, 59.0, 62.0]), (40.0, [55.0, 59.0, 64.0]), (45.0, [57.0, 60.0, 64.0])],
    lead: &[72.0, 0.0, 74.0, 76.0, 0.0, 79.0, 76.0, 0.0, 74.0, 0.0, 72.0, 0.0, 69.0, 0.0, 0.0, 0.0, 72.0, 0.0, 74.0, 76.0, 0.0, 79.0, 81.0, 0.0, 79.0, 0.0, 76.0, 0.0, 74.0, 0.0, 0.0, 0.0],
    lead_kind: Lead::Bell,
    swing: 0.12,
    ticks: false,
    four: false,
    arp: false,
};

const CLOCK: Song = Song {
    name: "CLOCK",
    bars: 24,
    chords: &[(45.0, [57.0, 60.0, 64.0]), (45.0, [57.0, 62.0, 65.0]), (41.0, [53.0, 57.0, 60.0]), (43.0, [55.0, 59.0, 62.0])],
    lead: &[81.0, 0.0, 81.0, 0.0, 79.0, 0.0, 76.0, 0.0, 77.0, 0.0, 76.0, 74.0, 72.0, 0.0, 74.0, 0.0, 76.0, 0.0, 76.0, 79.0, 81.0, 0.0, 84.0, 0.0, 83.0, 0.0, 79.0, 0.0, 74.0, 0.0, 0.0, 0.0],
    lead_kind: Lead::Saw,
    swing: 0.0,
    ticks: true,
    four: true,
    arp: true,
};

const DISC: Song = Song {
    name: "DISC",
    bars: 26,
    chords: &[(38.0, [62.0, 65.0, 69.0]), (46.0, [58.0, 62.0, 65.0]), (41.0, [60.0, 65.0, 69.0]), (48.0, [60.0, 64.0, 67.0])],
    lead: &[74.0, 77.0, 81.0, 0.0, 79.0, 77.0, 0.0, 74.0, 72.0, 0.0, 74.0, 0.0, 77.0, 0.0, 0.0, 0.0, 74.0, 77.0, 81.0, 0.0, 84.0, 81.0, 0.0, 79.0, 77.0, 0.0, 76.0, 0.0, 77.0, 0.0, 0.0, 0.0],
    lead_kind: Lead::Saw,
    swing: 0.0,
    ticks: false,
    four: true,
    arp: true,
};

const FORGE: Song = Song {
    name: "FORGE",
    bars: 28,
    chords: &[(48.0, [60.0, 64.0, 67.0]), (45.0, [57.0, 60.0, 64.0]), (41.0, [57.0, 60.0, 65.0]), (43.0, [55.0, 59.0, 62.0])],
    lead: &[84.0, 0.0, 79.0, 0.0, 76.0, 79.0, 84.0, 0.0, 83.0, 0.0, 79.0, 0.0, 74.0, 0.0, 79.0, 0.0, 81.0, 0.0, 76.0, 0.0, 72.0, 76.0, 81.0, 0.0, 79.0, 77.0, 76.0, 74.0, 72.0, 0.0, 0.0, 0.0],
    lead_kind: Lead::Chip,
    swing: 0.0,
    ticks: false,
    four: true,
    arp: true,
};

const PAD: Song = Song {
    name: "PADPORT",
    bars: 22,
    chords: &[(43.0, [59.0, 62.0, 67.0]), (40.0, [59.0, 64.0, 67.0]), (36.0, [60.0, 64.0, 67.0]), (38.0, [57.0, 62.0, 66.0])],
    lead: &[79.0, 0.0, 83.0, 0.0, 86.0, 0.0, 83.0, 0.0, 84.0, 0.0, 81.0, 0.0, 79.0, 0.0, 0.0, 0.0, 76.0, 0.0, 79.0, 0.0, 83.0, 0.0, 81.0, 79.0, 78.0, 0.0, 74.0, 0.0, 79.0, 0.0, 0.0, 0.0],
    lead_kind: Lead::Chip,
    swing: 0.2,
    ticks: false,
    four: false,
    arp: false,
};



pub(crate) fn render(s: &Song) -> Vec<i16> {
    let sr = RATE as f32;
    let bar = SAMPLES as f32 / s.bars as f32 / sr;
    let beat = bar / 4.0;
    let six = beat / 4.0;
    let mut out = vec![0f32; SAMPLES];
    let mut rng = Rng(0xBEEF + s.bars as u32);
    let (mut bass_lp, mut pad_lp, mut hat_hp, mut arp_lp, mut lead_lp) = (Lp(0.0), Lp(0.0), Lp(0.0), Lp(0.0), Lp(0.0));
    let (mut ph_bass, mut ph_arp, mut ph_lead, mut ph_mod) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
    let mut ph_pad = [0.0f32; 6];
    let mut lead_f = hz(72.0);
    let mut last_lead_k = usize::MAX;
    let mut lead_start = 0.0f32;
    for (i, o) in out.iter_mut().enumerate() {
        let t = i as f32 / sr;
        let b = ((t / bar) as usize).min(s.bars - 1);
        let in_bar = t - b as f32 * bar;
        let (root, tones) = s.chords[b % s.chords.len()];
        // sections: intro (first quarter), groove, full
        let section = b * 4 / s.bars;
        let beat_i = (in_bar / beat) as usize;
        let in_beat = in_bar % beat;
        // swung 16ths
        let six_raw = in_bar / six;
        let six_i = six_raw as usize;
        let swing_off = if six_i % 2 == 1 { s.swing * six } else { 0.0 };
        let in_six = (in_bar - six_i as f32 * six - swing_off).max(0.0);

        // kick
        let kick_on = if s.four { true } else { beat_i == 0 || beat_i == 2 || (beat_i == 3 && in_beat > beat * 0.5) };
        let kt = if s.four || beat_i != 3 { in_beat } else { in_beat - beat * 0.5 };
        let kick = if kick_on && section > 0 {
            let kf = 50.0 + 80.0 * (-kt * 30.0).exp();
            (TAU * kf * kt).sin() * (-kt * 8.0).exp() * 0.8
        } else {
            0.0
        };
        let duck = if s.four && section > 0 { 1.0 - 0.45 * (-in_beat * 10.0).exp() } else { 1.0 };
        let n = rng.next();
        // snare / clap on 2 and 4
        let snare = if beat_i % 2 == 1 && section > 0 { (n * 0.7 + (TAU * 210.0 * in_beat).sin() * 0.3) * (-in_beat * 18.0).exp() * 0.45 } else { 0.0 };
        let hn = n - hat_hp.run(n, 7000.0);
        let hat = if six_i % 2 == 1 || section == 3 { hn * (-in_six * 70.0).exp() * 0.22 } else { 0.0 };
        // the clock: a woody tick on every 16th, accent on the beat
        let tick = if s.ticks {
            let acc = if six_i % 4 == 0 { 1.0 } else { 0.45 };
            (TAU * 1800.0 * in_six).sin() * (-in_six * 220.0).exp() * 0.25 * acc
        } else {
            0.0
        };

        // bass: 8ths on the root, with a passing fifth
        let e8 = in_bar % (beat / 2.0);
        let e8_i = (in_bar / (beat / 2.0)) as usize;
        let bnote = root + if e8_i % 4 == 3 { 7.0 } else if e8_i % 2 == 1 { 12.0 } else { 0.0 };
        ph_bass += hz(bnote) / sr;
        let bass_src = if s.lead_kind == Lead::Chip { tri(ph_bass) * 1.2 } else { saw(ph_bass) };
        let bass = bass_lp.run(bass_src, 300.0 + 1100.0 * (-e8 * 12.0).exp()) * ((-e8 * 6.0).exp() * 0.7 + 0.3) * 0.55;

        // pad: two voices per tone
        let mut pad = 0.0;
        for (k, note) in tones.iter().enumerate() {
            for (d, det) in [-0.07f32, 0.07].iter().enumerate() {
                let p = &mut ph_pad[k * 2 + d];
                *p += hz(note + det) / sr;
                pad += if s.lead_kind == Lead::Chip { square(*p, 0.5) * 0.6 } else { saw(*p) };
            }
        }
        let pad = pad_lp.run(pad / 6.0, 1100.0 + 500.0 * (t * 0.3).sin()) * 0.38 * (in_bar / 0.3).min(1.0) * duck;

        // arpeggio
        let arp = if s.arp && section >= 1 {
            let seq = [0, 1, 2, 1, 2, 0, 2, 1];
            ph_arp += hz(tones[seq[six_i % 8]] + 12.0) / sr;
            arp_lp.run(square(ph_arp, 0.25), 3000.0) * (-in_six * 12.0).exp() * 0.16 * duck
        } else {
            0.0
        };

        // lead from the second half
        let lead = if section >= 2 {
            let k = (b * 8 + e8_i) % s.lead.len();
            let note = s.lead[k];
            if k != last_lead_k {
                last_lead_k = k;
                if note > 0.0 {
                    lead_start = t;
                }
            }
            let lt = t - lead_start;
            if note > 0.0 {
                let target = hz(note);
                lead_f += (target - lead_f) * if s.lead_kind == Lead::Chip { 1.0 } else { 0.006 };
                let vib = 1.0 + 0.005 * (TAU * 5.0 * t).sin() * (lt * 4.0).min(1.0);
                ph_lead += lead_f * vib / sr;
                ph_mod += lead_f * 2.0 / sr;
                let env = (lt * 200.0).min(1.0) * (0.5 + 0.5 * (-lt * 5.0).exp());
                let v = match s.lead_kind {
                    Lead::Chip => square(ph_lead, 0.25) * 0.5,
                    Lead::Bell => (TAU * ph_lead + 2.0 * (-lt * 6.0).exp() * (TAU * ph_mod).sin()).sin() * (-lt * 3.0).exp() * 1.4,
                    Lead::Saw => lead_lp.run(saw(ph_lead), 2500.0),
                };
                v * env * 0.2
            } else {
                lead_lp.run(0.0, 2500.0) * 0.0
            }
        } else {
            0.0
        };

        *o = kick + snare + hat + tick + bass * duck + pad + arp + lead;
    }
    // a wrapping echo so the loop joins cleanly
    let d = (six * 3.0 * sr) as usize;
    let dry = out.clone();
    let mut wet = vec![0f32; SAMPLES];
    for _ in 0..2 {
        for i in 0..SAMPLES {
            let j = (i + SAMPLES - d) % SAMPLES;
            wet[i] = dry[j] * 0.2 + wet[j] * 0.3;
        }
    }
    let mix: Vec<f32> = dry.iter().zip(&wet).map(|(a, b)| a + b).collect();
    normalize(&mix, 0.8)
}

fn normalize(x: &[f32], peak: f32) -> Vec<i16> {
    let m = x.iter().fold(1e-6f32, |m, v| m.max(v.abs()));
    x.iter().map(|v| (v / m * peak * 32767.0).round() as i16).collect()
}

/// Beats per minute of a song (the game syncs the clock zone to it).
pub fn bpm(bars: usize) -> f32 {
    let bar = SAMPLES as f32 / bars as f32 / RATE as f32;
    60.0 / (bar / 4.0)
}

fn music(out: &Path) {
    std::fs::create_dir_all(out.join("SND")).unwrap();
    for s in [HUB, CLOCK, DISC, FORGE, PAD] {
        let pcm = render(&s);
        let adpcm = lumen::adpcm::encode(&pcm);
        std::fs::write(out.join(format!("SND/{}.ADP", s.name)), &adpcm).unwrap();
        crate::music::write_wav_pub(&out.join(format!("../preview/{}.wav", s.name.to_lowercase())), &lumen::adpcm::decode(&adpcm));
        println!("music {}: {:.1} bpm, {} KB", s.name, bpm(s.bars), adpcm.len() / 1024);
    }
}

// ---------------------------------------------------------------- effects

pub(crate) fn effect(len: f32, mut f: impl FnMut(f32, f32, &mut Rng) -> f32) -> Vec<i16> {
    let n = (len * RATE as f32) as usize;
    let mut rng = Rng(11);
    let x: Vec<f32> = (0..n).map(|i| f(i as f32 / RATE as f32, len, &mut rng)).collect();
    normalize(&x, 0.8)
}

pub(crate) fn pcm(s: &[i16]) -> Vec<u8> {
    s.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn sfx(out: &Path) {
    let fade = |t: f32, len: f32| (t * 300.0).min(1.0) * (1.0 - t / len).max(0.0);
    let jump = effect(0.22, |t, len, _| square(220.0 * t + 1400.0 * t * t, 0.4) * 0.5 * fade(t, len));
    let hover = effect(0.5, |t, _, r| {
        // a loopable jet hiss: noise and a steady hum
        r.next() * 0.5 + (TAU * 140.0 * t).sin() * 0.3 + (TAU * 280.0 * t).sin() * 0.15
    });
    let mut lp = Lp(0.0);
    let land = effect(0.12, |t, len, r| lp.run(r.next(), 600.0) * 3.0 * fade(t, len) + (TAU * 90.0 * t).sin() * fade(t, len) * 0.6);
    let bit = effect(0.16, |t, len, _| {
        let f = if t < 0.05 { 1318.5 } else { 1975.5 };
        (TAU * f * t).sin() * fade(t, len)
    });
    let spin = effect(0.35, |t, len, r| {
        let w = (TAU * (400.0 + 600.0 * (t * 18.0).sin().abs()) * t).sin() * 0.4;
        (w + r.next() * 0.3) * fade(t, len)
    });
    let mut lp2 = Lp(0.0);
    let pop = effect(0.3, |t, len, r| {
        (square(600.0 * t - 900.0 * t * t, 0.5) * 0.4 + lp2.run(r.next(), 2000.0) * 0.8) * fade(t, len)
    });
    let hurt = effect(0.4, |t, len, _| square(300.0 * t - 250.0 * t * t, 0.3) * 0.5 * fade(t, len) * (1.0 + 0.5 * (TAU * 30.0 * t).sin()));
    let chime = effect(1.6, |t, _, _| {
        let notes = [72.0, 76.0, 79.0, 84.0];
        let mut v = 0.0;
        for (k, n) in notes.iter().enumerate() {
            let tt = t - k as f32 * 0.09;
            if tt > 0.0 {
                v += (TAU * hz(*n) * tt).sin() * (-tt * 2.5).exp() * 0.4;
            }
        }
        v
    });
    let fanfare = effect(2.6, |t, _, _| {
        let notes = [(0.0, 67.0), (0.15, 72.0), (0.3, 76.0), (0.45, 79.0), (0.75, 84.0), (0.75, 76.0), (0.75, 79.0)];
        let mut v = 0.0;
        for (at, n) in notes {
            let tt = t - at;
            if tt > 0.0 {
                let f = hz(n);
                v += (square(f * tt, 0.5) * 0.3 + (TAU * f * tt).sin() * 0.5) * (-tt * if at > 0.7 { 1.2 } else { 6.0 }).exp() * 0.35;
            }
        }
        v
    });
    let beep = effect(0.08, |t, len, _| square(1000.0 * t, 0.5) * 0.4 * fade(t, len));
    let select = effect(0.18, |t, len, _| ((TAU * 880.0 * t).sin() + (TAU * 1320.0 * t).sin() * 0.5) * fade(t, len));
    let boing = effect(0.45, |t, len, _| (TAU * (180.0 + 300.0 * (t * 9.0).sin().abs()) * t).sin() * fade(t, len));
    let mut lp3 = Lp(0.0);
    let warp = effect(1.0, |t, len, r| {
        let sweep = (TAU * (200.0 * t + 1200.0 * t * t)).sin() * 0.4;
        (sweep + lp3.run(r.next(), 500.0 + 4000.0 * t / len) * 1.2) * (t * 8.0).min(1.0) * (1.0 - t / len)
    });
    let laser = effect(0.5, |t, _, r| {
        // loopable buzz
        square(120.0 * t, 0.5) * 0.3 + (TAU * 960.0 * t).sin() * 0.2 + r.next() * 0.15
    });
    let mut lp4 = Lp(0.0);
    let thunk = effect(0.2, |t, len, r| (lp4.run(r.next(), 300.0) * 4.0 + (TAU * 70.0 * t).sin()) * fade(t, len));
    for (name, s) in [
        ("JUMP", jump),
        ("HOVER", hover),
        ("LAND", land),
        ("BIT", bit),
        ("SPIN", spin),
        ("POP", pop),
        ("HURT", hurt),
        ("CHIME", chime),
        ("FANFARE", fanfare),
        ("BEEP", beep),
        ("SELECT", select),
        ("BOING", boing),
        ("WARP", warp),
        ("LASER", laser),
        ("THUNK", thunk),
    ] {
        write_lz(out, &format!("SND/{}.LZ", name), &pcm(&s));
    }
}

// ---------------------------------------------------------------- box art

fn cover(out: &Path, sdk: &Path) {
    let audiowide = font(sdk, "Audiowide-Regular.ttf");
    let n = 480;
    let mut img = Img::new(n, n, [0.0; 4]);
    // the mainboard in perspective
    let horizon = 250.0;
    img.map(|x, y, _| {
        let yf = y as f32;
        if yf < horizon {
            let t = yf / horizon;
            [0.03 + 0.05 * t, 0.06 + 0.2 * t, 0.12 + 0.18 * t, 1.0]
        } else {
            let d = (yf - horizon) / (n as f32 - horizon);
            let z = 1.0 / (d + 0.02);
            let u = (x as f32 - 240.0) / 240.0 * z;
            let line = ((u * 2.0).fract().abs() < 0.04) as i32 as f32 + ((z * 1.5).fract() < 0.05) as i32 as f32;
            let g = 0.12 + 0.2 * d;
            [0.03 + line * 0.3 * d, g + line * 0.4 * d, 0.1 + line * 0.25 * d, 1.0]
        }
    });
    // the chips on the horizon
    for (cx, w, h) in [(70.0, 90.0, 40.0), (380.0, 110.0, 50.0), (240.0, 60.0, 26.0)] {
        img.rect((cx - w / 2.0) as i32, (horizon - h) as i32, w as i32, h as i32, [0.08, 0.08, 0.1, 1.0]);
        img.rect((cx - w / 2.0) as i32, (horizon - h) as i32, w as i32, 3, [0.3, 0.9, 1.0, 0.9]);
    }
    // Pip: chrome head, visor, white body
    let (px, py) = (240.0f32, 330.0f32);
    for y in 0..n {
        for x in 0..n {
            let (fx, fy) = (x as f32, y as f32);
            // body
            let bx = (fx - px) / 62.0;
            let by = (fy - (py + 60.0)) / 70.0;
            if bx * bx + by * by < 1.0 && fy > py + 10.0 {
                let l = 0.75 + 0.25 * (-bx * 0.8 - by * 0.5);
                img.set(x as i32, y as i32, [0.9 * l, 0.92 * l, 0.96 * l, 1.0]);
            }
            // head
            let hx = (fx - px) / 92.0;
            let hy = (fy - (py - 50.0)) / 82.0;
            let r2 = hx * hx + hy * hy;
            if r2 < 1.0 {
                let nz = (1.0 - r2).sqrt();
                let up = -hy;
                let env = if up > 0.0 { [0.55 - 0.3 * up, 0.8 - 0.2 * up, 0.9] } else { [0.3, 0.5 + 0.2 * up, 0.35] };
                let spec = (-((hx + 0.35).powi(2) + (hy + 0.45).powi(2)) * 18.0).exp();
                let rim = (1.0 - nz).powi(3) * 0.4;
                img.set(x as i32, y as i32, [env[0] + spec + rim, env[1] + spec + rim, env[2] + spec + rim, 1.0]);
                // visor
                let vx = hx / 0.72;
                let vy = (hy - 0.08) / 0.46;
                if vx * vx + vy * vy < 1.0 {
                    img.set(x as i32, y as i32, [0.03, 0.06, 0.12, 1.0]);
                }
            }
        }
    }
    // eyes
    for ex in [-26.0f32, 26.0] {
        for y in -18i32..=18 {
            for x in -11i32..=11 {
                if (x * x) as f32 / 121.0 + (y * y) as f32 / 324.0 <= 1.0 {
                    img.set((px + ex) as i32 + x, (py - 44.0) as i32 + y, [0.35, 0.95, 1.0, 1.0]);
                }
            }
        }
    }
    // antenna with its light
    img.rect(px as i32 - 2, (py - 175.0) as i32, 5, 46, [0.7, 0.72, 0.75, 1.0]);
    for y in -14i32..=14 {
        for x in -14i32..=14 {
            let d = ((x * x + y * y) as f32).sqrt() / 14.0;
            if d < 1.0 {
                img.blend(px as i32 + x, (py - 180.0) as i32 + y, [1.0, 0.6, 0.25, (1.0 - d).powf(0.5)]);
            }
        }
    }
    // title
    let title = "PIP";
    let tw = Img::text_width(&audiowide, title, 120.0);
    img.text(&audiowide, title, 120.0, 240.0 - tw / 2.0 + 4.0, 124.0, [0.0, 0.1, 0.15], 0.0);
    img.text(&audiowide, title, 120.0, 240.0 - tw / 2.0, 120.0, [1.0, 1.0, 1.0], 0.0);
    let sub = "INSIDE THE TANDEM";
    let sw = Img::text_width(&audiowide, sub, 30.0);
    img.text(&audiowide, sub, 30.0, 240.0 - sw / 2.0, 160.0, [0.4, 0.95, 1.0], 0.0);
    // halve and save
    let mut small = Img::new(240, 240, [0.0; 4]);
    for y in 0..240 {
        for x in 0..240 {
            let mut c = [0.0; 4];
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let p = img.get(x * 2 + dx, y * 2 + dy);
                for k in 0..4 {
                    c[k] += p[k] * 0.25;
                }
            }
            small.set(x as i32, y as i32, c);
        }
    }
    std::fs::create_dir_all(out.join("ART")).unwrap();
    small.save_png(&out.join("ART/ICON.PNG"));
}

/// "Intella Sounds Vol. 1": a sampler audio CD of the launch games' music
/// (a folder of WAV tracks, which the console treats as an audio CD). Each
/// loop plays twice and fades out, as on a soundtrack album.
pub fn sampler(out: &Path) {
    std::fs::create_dir_all(out).unwrap();
    let album = |pcm: &[i16]| -> Vec<i16> {
        let mut v: Vec<i16> = pcm.iter().chain(pcm.iter()).copied().collect();
        let fade = (RATE * 6) as usize;
        let n = v.len();
        for (i, s) in v[n - fade..].iter_mut().enumerate() {
            *s = (*s as f32 * (1.0 - i as f32 / fade as f32)) as i16;
        }
        v
    };
    let mut tracks: Vec<(&str, Vec<i16>)> = vec![("Harbour Loop (Lumen Prix)", album(&crate::music::render_music()))];
    for (title, s) in [("Mainboard", HUB), ("Clock Core", CLOCK), ("Disc Drive", DISC), ("Lumen Forge", FORGE), ("Pad Port", PAD)] {
        tracks.push((title, album(&render(&s))));
    }
    for (i, (title, pcm)) in tracks.iter().enumerate() {
        crate::music::write_wav_pub(&out.join(format!("{:02} {}.wav", i + 1, title)), pcm);
    }
    println!("sampler CD: {} tracks in {}", tracks.len(), out.display());
}
