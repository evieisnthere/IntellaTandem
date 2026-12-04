//! Lumen Prix's textures, drawn procedurally, and its fonts.

use std::path::Path;

use crate::img::{argb4444_file, fbm, pal8_file, Img};
use crate::write_lz;

fn font(sdk: &Path, name: &str) -> fontdue::Font {
    let bytes = std::fs::read(sdk.join("fonts").join(name)).expect("font");
    fontdue::Font::from_bytes(bytes, fontdue::FontSettings::default()).expect("font")
}

pub fn build(out: &Path, sdk: &Path) {
    let orbitron = font(sdk, "Orbitron.ttf");
    let exo = font(sdk, "Exo2.ttf");
    let preview = out.join("../preview");
    let _ = std::fs::create_dir_all(&preview);
    let mut save = |name: &str, img: &Img, alpha: bool| {
        let data = if alpha { argb4444_file(img) } else { pal8_file(img) };
        write_lz(out, &format!("TEX/{}.LZ", name.to_uppercase()), &data);
        img.save_png(&preview.join(format!("{}.png", name)));
    };

    // Road: dark blue-grey asphalt, edge lines, lane dashes, a racing line.
    let mut road = Img::new(128, 256, [0.0; 4]);
    road.map(|x, y, _| {
        let n = fbm(x, y, 128, 8, 1) * 0.5 + fbm(x, y, 128, 32, 2) * 0.5;
        let g = 0.2 + n * 0.12;
        [g * 0.92, g * 0.95, g * 1.1, 1.0]
    });
    for x in [4, 120] {
        road.rect(x, 0, 4, 256, [0.95, 0.95, 1.0, 0.95]);
    }
    for lane in [42, 84] {
        for y in (0..256).step_by(64) {
            road.rect(lane, y, 2, 30, [0.9, 0.9, 0.95, 0.75]);
        }
    }
    road.map(|x, _y, c| {
        // darker racing groove in the middle
        let d = ((x as f32 - 64.0) / 20.0).powi(2);
        let k = 1.0 - 0.12 * (-d).exp();
        [c[0] * k, c[1] * k, c[2] * k, 1.0]
    });
    save("road", &road, false);

    // Barrier: brushed white panels with sponsor boards.
    let mut wall = Img::new(256, 64, [0.0; 4]);
    wall.map(|x, y, _| {
        let n = fbm(x, y, 64, 4, 3) * 0.08 + fbm(x * 4, y / 4, 256, 64, 4) * 0.05;
        let g = 0.78 + n;
        [g, g * 1.01, g * 1.04, 1.0]
    });
    for x in (0..256).step_by(64) {
        wall.rect(x as i32, 0, 1, 64, [0.3, 0.32, 0.38, 0.8]);
    }
    let boards: [(&str, [f32; 3], [f32; 3]); 2] = [
        ("INTELLA", [0.07, 0.1, 0.2], [0.55, 0.8, 1.0]),
        ("LUMEN PRIX", [0.85, 0.15, 0.4], [1.0, 1.0, 1.0]),
    ];
    for (k, (txt, bg, fg)) in boards.iter().enumerate() {
        let x0 = k as i32 * 128 + 6;
        wall.rect(x0, 14, 116, 36, [bg[0], bg[1], bg[2], 1.0]);
        let size = 22.0;
        let tw = Img::text_width(&orbitron, txt, size).min(110.0);
        let size = if tw >= 110.0 { size * 106.0 / Img::text_width(&orbitron, txt, size) } else { size };
        let tw = Img::text_width(&orbitron, txt, size);
        wall.text(&orbitron, txt, size, x0 as f32 + 58.0 - tw * 0.5, 40.0, *fg, 0.0);
    }
    wall.rect(0, 0, 256, 3, [0.15, 0.16, 0.2, 1.0]);
    wall.rect(0, 61, 256, 3, [0.15, 0.16, 0.2, 1.0]);
    save("wall", &wall, false);

    // Facade: glass and window grid, some windows lit warm or cool.
    let mut facade = Img::new(128, 128, [0.0; 4]);
    facade.map(|x, y, _| {
        let n = fbm(x, y, 128, 4, 5) * 0.08;
        let g = 0.16 + n;
        [g * 0.9, g, g * 1.2, 1.0]
    });
    let mut seed = 12345u32;
    let mut rnd = || {
        seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
        (seed >> 16) as f32 / 65536.0
    };
    for cy in 0..8 {
        for cx in 0..8 {
            let r = rnd();
            let col = if r < 0.35 {
                [1.0, 0.82, 0.55, 1.0]
            } else if r < 0.5 {
                [0.6, 0.85, 1.0, 1.0]
            } else {
                [0.25, 0.3, 0.42, 1.0]
            };
            facade.rect(cx * 16 + 3, cy * 16 + 4, 10, 9, col);
            facade.rect(cx * 16 + 3, cy * 16 + 4, 10, 2, [1.0, 1.0, 1.0, 0.15]);
        }
    }
    for k in 0..8 {
        facade.rect(0, k * 16, 128, 1, [0.05, 0.05, 0.08, 1.0]);
    }
    save("facade", &facade, false);

    // Concrete.
    let mut concrete = Img::new(64, 64, [0.0; 4]);
    concrete.map(|x, y, _| {
        let g = 0.55 + fbm(x, y, 64, 8, 6) * 0.25 - 0.12;
        [g, g, g * 1.04, 1.0]
    });
    concrete.rect(0, 0, 64, 1, [0.2, 0.2, 0.22, 0.6]);
    save("concrete", &concrete, false);

    // Boost pad: chevrons, cyan to magenta (drawn additive).
    let mut boost = Img::new(64, 64, [0.0, 0.0, 0.0, 0.0]);
    boost.map(|x, y, _| {
        let fx = (x as f32 - 31.5).abs() / 32.0;
        let v = ((y as f32 / 64.0 + fx * 0.5) * 3.0).fract();
        let on: f32 = if v < 0.42 { 1.0 } else { 0.18 };
        let t = y as f32 / 63.0;
        let edge = if fx > 0.9 { 1.0 } else { 0.0 };
        let a = (on * 0.9 + edge).min(1.0);
        [0.3 + 0.7 * t, 1.0 - 0.6 * t, 1.0, a]
    });
    save("boost", &boost, true);

    // Neon: a soft bright core (tinted by vertex colour, drawn additive).
    let mut neon = Img::new(16, 16, [0.0; 4]);
    neon.map(|_x, y, _| {
        let d = ((y as f32 - 7.5) / 8.0).abs();
        let a = (1.0 - d).powf(1.5);
        let core = if d < 0.25 { 1.0 } else { 0.85 };
        [core, core, core, a]
    });
    save("neon", &neon, true);

    // Gantry: top half a league banner, bottom half the start checker.
    let mut gantry = Img::new(256, 128, [0.06, 0.07, 0.12, 1.0]);
    gantry.rect(0, 2, 256, 2, [0.3, 0.9, 1.0, 1.0]);
    gantry.rect(0, 60, 256, 2, [0.3, 0.9, 1.0, 1.0]);
    let t = "LUMEN PRIX";
    let tw = Img::text_width(&orbitron, t, 34.0);
    gantry.text(&orbitron, t, 34.0, 128.0 - tw * 0.5, 45.0, [1.0, 1.0, 1.0], 0.0);
    for y in 0..4 {
        for x in 0..32 {
            let c = if (x + y) % 2 == 0 { 0.95 } else { 0.08 };
            gantry.rect(x * 8, 64 + y * 16, 8, 16, [c, c, c, 1.0]);
        }
    }
    save("gantry", &gantry, false);

    // Water: blue-green ripples (the game scrolls it).
    let mut water = Img::new(128, 128, [0.0; 4]);
    water.map(|x, y, _| {
        let n = fbm(x, y, 128, 8, 9);
        let r = (fbm(x, y, 128, 16, 10) * 6.0).fract();
        let glint = if r > 0.93 { 0.25 } else { 0.0 };
        [0.05 + n * 0.08 + glint, 0.12 + n * 0.12 + glint, 0.22 + n * 0.14 + glint, 1.0]
    });
    save("water", &water, false);

    // Environment map for the craft's chrome: a sphere map of the evening sky
    // above, the city's lights at the horizon and dark water below.
    let mut env = Img::new(128, 128, [0.0; 4]);
    env.map(|x, y, _| {
        let (u, v) = (x as f32 / 63.5 - 1.0, y as f32 / 63.5 - 1.0);
        let r2 = u * u + v * v;
        if r2 > 1.0 {
            return [0.1, 0.1, 0.15, 1.0];
        }
        // reflection direction's height: top of the sphere map is the sky
        let up = -v;
        let sky_top = [0.2, 0.28, 0.6];
        let horizon = [1.0, 0.6, 0.4];
        let ground = [0.05, 0.06, 0.1];
        let c = if up > 0.0 {
            let t = up.powf(0.6);
            [horizon[0] + (sky_top[0] - horizon[0]) * t, horizon[1] + (sky_top[1] - horizon[1]) * t, horizon[2] + (sky_top[2] - horizon[2]) * t]
        } else {
            let t = (-up).powf(0.4);
            let lights = if (fbm(x, y, 128, 32, 11) * 10.0).fract() > 0.9 && up > -0.3 { 0.8 } else { 0.0 };
            [ground[0] + lights + (horizon[0] * 0.4 - ground[0]) * (1.0 - t), ground[1] + lights * 0.7 + (horizon[1] * 0.3) * (1.0 - t), ground[2] + lights * 0.4 + 0.1 * (1.0 - t)]
        };
        // a bright sun glint
        let sun = (-(((u + 0.45).powi(2) + (v + 0.15).powi(2)) * 60.0)).exp();
        [c[0] + sun, c[1] + sun * 0.9, c[2] + sun * 0.7, 1.0]
    });
    save("env", &env, false);

    // Glow sprite for engines, lights and the sun.
    let mut glow = Img::new(32, 32, [0.0; 4]);
    glow.map(|x, y, _| {
        let d = (((x as f32 - 15.5) / 16.0).powi(2) + ((y as f32 - 15.5) / 16.0).powi(2)).sqrt();
        let a = (1.0 - d).max(0.0).powf(2.2);
        [1.0, 1.0, 1.0, a]
    });
    save("glow", &glow, true);

    // Distant skyline: a silhouette strip with lit windows, alpha above.
    let mut sky = Img::new(512, 64, [0.0; 4]);
    let mut h = 20.0f32;
    for x in 0..512 {
        if x % 9 == 0 {
            h = 10.0 + fbm(x, 0, 512, 16, 12) * 40.0 + if fbm(x, 3, 512, 64, 13) > 0.62 { 14.0 } else { 0.0 };
        }
        for y in 0..64 {
            let from_bottom = 63 - y;
            if (from_bottom as f32) < h {
                let lit = ((x * 7 + y * 13) % 23 == 0) && (y % 3 == 0);
                let c = if lit { [1.0, 0.8, 0.5, 1.0] } else { [0.08, 0.08, 0.14, 1.0] };
                sky.set(x as i32, y as i32, c);
            }
        }
    }
    save("skyline", &sky, true);

    // Craft livery: white body panels, a stripe and a number board, tinted
    // per team by vertex colour.
    let mut craft = Img::new(128, 64, [0.0; 4]);
    craft.map(|x, y, _| {
        let n = fbm(x, y, 64, 8, 14) * 0.05;
        let g = 0.9 + n;
        [g, g, g, 1.0]
    });
    craft.rect(0, 24, 128, 8, [0.15, 0.15, 0.2, 1.0]);
    craft.rect(0, 33, 128, 3, [1.0, 1.0, 1.0, 1.0]);
    for x in (0..128).step_by(32) {
        craft.rect(x, 0, 1, 64, [0.4, 0.4, 0.45, 1.0]);
    }
    craft.rect(80, 40, 40, 20, [0.08, 0.08, 0.12, 1.0]);
    let t = "LP";
    craft.text(&exo, t, 16.0, 88.0, 56.0, [1.0, 1.0, 1.0], 0.2);
    save("craft", &craft, false);

    // Fonts.
    let fonts: [(&str, &str, f32, f32); 3] = [
        ("HUD", "Exo2.ttf", 24.0, 0.18),
        ("BIG", "Orbitron.ttf", 56.0, 0.0),
        ("SMALL", "Rajdhani-SemiBold.ttf", 17.0, 0.0),
    ];
    for (name, file, size, slant) in fonts {
        let ttf = std::fs::read(sdk.join("fonts").join(file)).expect("font");
        let baked = tandem_sdk::font::bake(&ttf, size, slant);
        write_lz(out, &format!("FONT/{}.LZ", name), &baked);
    }
}
