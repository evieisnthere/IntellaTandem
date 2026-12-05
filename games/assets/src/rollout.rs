//! ROLLOUT's disc: neon tile textures, the marble's chrome environment, its
//! fonts, synthesised effects, a driving music loop and the box art.

use std::f32::consts::TAU;
use std::path::Path;

use crate::img::{argb4444_file, fbm, pal8_file, Img};
use crate::pip::{effect, font, hz, pcm, render, square, Lead, Lp, Song};
use crate::write_lz;

pub fn build(out: &Path, sdk: &Path) {
    textures(out, sdk);
    sounds(out);
    cover(out, sdk);
}

fn textures(out: &Path, sdk: &Path) {
    let preview = out.join("../preview");
    let _ = std::fs::create_dir_all(&preview);
    let save = |name: &str, img: &Img, alpha: bool| {
        let data = if alpha { argb4444_file(img) } else { pal8_file(img) };
        write_lz(out, &format!("TEX/{}.LZ", name.to_uppercase()), &data);
        img.save_png(&preview.join(format!("{}.png", name)));
    };

    // Track tile: dark glassy panel with a bright rim and a faint inner grid.
    // Tinted per zone by vertex colour, so it is drawn near-white.
    let mut tile = Img::new(64, 64, [0.0; 4]);
    tile.map(|x, y, _| {
        let e = |v: usize| (v.min(63 - v)) as f32;
        let edge = e(x).min(e(y));
        let rim = if edge < 2.0 { 1.0 } else if edge < 4.0 { 0.55 } else { 0.0 };
        let inner = if (x % 16 == 8 || y % 16 == 8) && edge > 4.0 { 0.18 } else { 0.0 };
        let n = fbm(x, y, 64, 8, 5) * 0.05;
        let base = 0.16 + n;
        let v = (base + rim * 0.84 + inner).min(1.0);
        [v, v, v, 1.0]
    });
    save("tile", &tile, false);

    // Side walls of a tile: vertical bands that read as speed.
    let mut side = Img::new(32, 32, [0.0; 4]);
    side.map(|x, y, _| {
        let top = if y < 3 { 1.0 } else { 0.0 };
        let band = if x % 8 < 2 { 0.25 } else { 0.0 };
        let v = 0.1 + top * 0.9 + band * (1.0 - y as f32 / 32.0);
        [v, v, v, 1.0]
    });
    save("side", &side, false);

    // Chrome environment for the marble: a dark sky with a sunset band and
    // a neon floor grid below.
    let mut env = Img::new(128, 128, [0.0; 4]);
    env.map(|x, y, _| {
        let (u, v) = (x as f32 / 63.5 - 1.0, y as f32 / 63.5 - 1.0);
        if u * u + v * v > 1.0 {
            return [0.05, 0.05, 0.08, 1.0];
        }
        let up = -v;
        if up > 0.0 {
            let band = (-(up - 0.15).powi(2) * 30.0).exp();
            [0.1 + band * 0.9, 0.08 + band * 0.35, 0.25 + band * 0.4 + up * 0.2, 1.0]
        } else {
            let gx = ((u * 6.0).fract() < 0.12) as i32 as f32;
            let gy = ((up * 8.0).fract().abs() < 0.12) as i32 as f32;
            let g = (gx + gy).min(1.0) * (1.0 + up);
            [0.04 + g * 0.2, 0.05 + g * 0.8, 0.12 + g * 0.9, 1.0]
        }
    });
    save("env", &env, false);

    let mut glow = Img::new(32, 32, [0.0; 4]);
    glow.map(|x, y, _| {
        let d = (((x as f32 - 15.5) / 16.0).powi(2) + ((y as f32 - 15.5) / 16.0).powi(2)).sqrt();
        [1.0, 1.0, 1.0, (1.0 - d).max(0.0).powf(2.0)]
    });
    save("glow", &glow, true);

    let mut shadow = Img::new(32, 32, [0.0; 4]);
    shadow.map(|x, y, _| {
        let d = (((x as f32 - 15.5) / 16.0).powi(2) + ((y as f32 - 15.5) / 16.0).powi(2)).sqrt();
        let g = 1.0 - 0.7 * (1.0 - d).clamp(0.0, 1.0).powf(0.7);
        [g, g, g, 1.0]
    });
    save("shadow", &shadow, false);

    // Fonts.
    for (name, file, size) in [("HUD", "Audiowide-Regular.ttf", 24.0), ("BIG", "Audiowide-Regular.ttf", 60.0), ("SMALL", "Rajdhani-SemiBold.ttf", 18.0)] {
        let ttf = std::fs::read(sdk.join("fonts").join(file)).expect("font");
        write_lz(out, &format!("FONT/{}.LZ", name), &tandem_sdk::font::bake(&ttf, size, 0.0));
    }
}

const RUN: Song = Song {
    name: "ROLLOUT",
    bars: 28,
    chords: &[(38.0, [57.0, 62.0, 65.0]), (34.0, [58.0, 62.0, 65.0]), (36.0, [55.0, 60.0, 64.0]), (33.0, [57.0, 61.0, 64.0])],
    lead: &[74.0, 0.0, 77.0, 0.0, 81.0, 0.0, 79.0, 77.0, 0.0, 74.0, 0.0, 0.0, 76.0, 77.0, 76.0, 72.0, 74.0, 0.0, 77.0, 0.0, 82.0, 0.0, 81.0, 79.0, 0.0, 77.0, 0.0, 76.0, 0.0, 0.0, 73.0, 0.0],
    lead_kind: Lead::Saw,
    swing: 0.0,
    ticks: false,
    four: true,
    arp: true,
};

fn sounds(out: &Path) {
    std::fs::create_dir_all(out.join("SND")).unwrap();
    let music = render(&RUN);
    let adpcm = tandem_sdk_adpcm(&music);
    std::fs::write(out.join("SND/ROLLOUT.ADP"), &adpcm).unwrap();

    let fade = |t: f32, len: f32| (t * 300.0).min(1.0) * (1.0 - t / len).max(0.0);
    // a loopable rolling rumble: filtered noise with a low hum
    let mut lp = Lp(0.0);
    let roll = effect(0.5, |t, _, r| lp.run(r.next(), 260.0) * 3.0 + (TAU * 60.0 * t).sin() * 0.25 + (TAU * 120.0 * t).sin() * 0.1);
    let jump = effect(0.2, |t, len, _| square(260.0 * t + 1600.0 * t * t, 0.35) * 0.5 * fade(t, len));
    let mut lp2 = Lp(0.0);
    let land = effect(0.14, |t, len, r| (lp2.run(r.next(), 500.0) * 3.0 + (TAU * 80.0 * t).sin() * 0.7) * fade(t, len));
    let gem = effect(0.25, |t, len, _| {
        let f = if t < 0.06 { hz(88.0) } else { hz(95.0) };
        ((TAU * f * t).sin() + (TAU * f * 2.0 * t).sin() * 0.3) * fade(t, len)
    });
    let boost = effect(0.6, |t, len, r| ((TAU * (300.0 * t + 900.0 * t * t)).sin() * 0.5 + r.next() * 0.2) * (t * 20.0).min(1.0) * (1.0 - t / len));
    let mut lp3 = Lp(0.0);
    let crash = effect(1.2, |t, len, r| {
        let shards = if (t * 37.0).fract() < 0.1 { (TAU * (2000.0 + 3000.0 * (t * 13.0).sin().abs()) * t).sin() * 0.3 } else { 0.0 };
        (lp3.run(r.next(), 900.0 * (1.0 - t / len) + 100.0) * 2.5 + r.next() * 0.4 * (-t * 6.0).exp() + shards * (-t * 3.0).exp()) * (1.0 - t / len)
    });
    let fall = effect(1.0, |t, len, _| (TAU * (700.0 * t - 280.0 * t * t)).sin() * 0.5 * (1.0 - t / len));
    let select = effect(0.18, |t, len, _| ((TAU * 880.0 * t).sin() + (TAU * 1320.0 * t).sin() * 0.5) * fade(t, len));
    let beep = effect(0.08, |t, len, _| square(1000.0 * t, 0.5) * 0.4 * fade(t, len));
    let go = effect(0.5, |t, len, _| square(2000.0 * t, 0.5) * 0.4 * fade(t, len));
    let zone = effect(1.4, |t, _, _| {
        let notes = [(0.0, 74.0), (0.1, 78.0), (0.2, 81.0), (0.3, 86.0)];
        let mut v = 0.0;
        for (at, n) in notes {
            let tt = t - at;
            if tt > 0.0 {
                v += (square(hz(n) * tt, 0.5) * 0.25 + (TAU * hz(n) * tt).sin() * 0.5) * (-tt * 2.2).exp() * 0.4;
            }
        }
        v
    });
    for (name, s) in [
        ("ROLL", roll),
        ("JUMP", jump),
        ("LAND", land),
        ("GEM", gem),
        ("BOOST", boost),
        ("CRASH", crash),
        ("FALL", fall),
        ("SELECT", select),
        ("BEEP", beep),
        ("GO", go),
        ("ZONE", zone),
    ] {
        write_lz(out, &format!("SND/{}.LZ", name), &pcm(&s));
    }
}

fn tandem_sdk_adpcm(pcm: &[i16]) -> Vec<u8> {
    lumen::adpcm::encode(pcm)
}

fn cover(out: &Path, sdk: &Path) {
    let audiowide = font(sdk, "Audiowide-Regular.ttf");
    let n = 480;
    let mut img = Img::new(n, n, [0.0; 4]);
    let horizon = 200.0;
    // dusk sky over a neon track running down to the horizon
    img.map(|x, y, _| {
        let (xf, yf) = (x as f32, y as f32);
        if yf < horizon {
            let t = yf / horizon;
            let band = (-(t - 0.92).powi(2) * 60.0).exp();
            [0.06 + 0.2 * t + band * 0.8, 0.03 + 0.05 * t + band * 0.3, 0.18 + 0.15 * t + band * 0.2, 1.0]
        } else {
            let d = (yf - horizon) / (n as f32 - horizon);
            let half = 12.0 + d * 230.0;
            let u = (xf - 240.0) / half;
            if u.abs() > 1.0 {
                return [0.02, 0.02, 0.05, 1.0];
            }
            let z = 1.0 / (d + 0.03);
            let rim = (u.abs() > 0.94) as i32 as f32;
            let lane = ((u * 3.5).fract().abs() < 0.03) as i32 as f32;
            let row = ((z * 0.8).fract() < 0.06) as i32 as f32;
            let g = (rim + (lane + row) * 0.5).min(1.0);
            [0.05 + g * 0.2 * (0.4 + d), 0.08 + g * 0.9 * (0.4 + d), 0.16 + g * (0.4 + d), 1.0]
        }
    });
    // the marble, mid-air
    let (cx, cy, r) = (250.0f32, 330.0f32, 70.0f32);
    for y in 0..n {
        for x in 0..n {
            let (dx, dy) = ((x as f32 - cx) / r, (y as f32 - cy) / r);
            let r2 = dx * dx + dy * dy;
            if r2 < 1.0 {
                let up = -dy;
                let c = if up > 0.0 { [0.4 + up * 0.5, 0.25 + up * 0.2, 0.45 + up * 0.3] } else { [0.05, 0.35 - up * 0.4, 0.5 - up * 0.4] };
                let spec = (-((dx + 0.35).powi(2) + (dy + 0.45).powi(2)) * 16.0).exp();
                let rim = (1.0 - (1.0 - r2).sqrt()).powi(3) * 0.5;
                img.set(x as i32, y as i32, [c[0] + spec + rim, c[1] + spec + rim, c[2] + spec + rim, 1.0]);
            }
            // speed streaks behind it
            let (sx, sy) = (x as f32 - cx, y as f32 - cy);
            if sy > -r && sy < r && sx < -r && sx > -r - 140.0 && (y % 12) < 2 {
                img.blend(x as i32, y as i32, [0.5, 1.0, 1.0, 0.5 * (1.0 + (sx + r) / 140.0)]);
            }
        }
    }
    let title = "ROLLOUT";
    let tw = Img::text_width(&audiowide, title, 90.0);
    img.text(&audiowide, title, 90.0, 240.0 - tw / 2.0 + 4.0, 114.0, [0.15, 0.0, 0.2], 0.0);
    img.text(&audiowide, title, 90.0, 240.0 - tw / 2.0, 110.0, [1.0, 1.0, 1.0], 0.0);
    let sub = "ENDLESS DOWNHILL";
    let sw = Img::text_width(&audiowide, sub, 26.0);
    img.text(&audiowide, sub, 26.0, 240.0 - sw / 2.0, 150.0, [1.0, 0.55, 0.8], 0.0);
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
