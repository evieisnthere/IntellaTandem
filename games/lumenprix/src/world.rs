//! The world around the track: the evening sky, the sun, the distant
//! skyline, the city's ground and the harbour water.

use common::{self as c, V3};
use tandem::cmd;
use tandem::gpu::Texture;
use tandem::math::Mat4;

use crate::gfx::{rgba, Gfx, Pass, Vtx};

/// Towards the sun (low in the west), matching the baked lighting.
pub const SUN: V3 = [-0.62, 0.45, 0.22];
pub const WATER_EDGE: f32 = -45.0;

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

/// Sky colour in a direction.
pub fn sky_color(d: V3) -> [f32; 3] {
    let zenith = [0.07, 0.09, 0.26];
    let mid = [0.3, 0.27, 0.55];
    let horizon_sun = [1.0, 0.58, 0.32];
    let horizon_away = [0.78, 0.45, 0.55];
    let sun = c::norm(SUN);
    let toward = (c::dot(c::norm([d[0], 0.0, d[2]]), c::norm([sun[0], 0.0, sun[2]])) * 0.5 + 0.5).powf(1.5);
    let horizon = mix(horizon_away, horizon_sun, toward);
    let h = d[1].max(0.0);
    if h < 0.25 {
        mix(horizon, mid, h / 0.25)
    } else {
        mix(mid, zenith, ((h - 0.25) / 0.75).powf(0.7))
    }
}

/// The fog matches the horizon behind the camera's view.
pub fn fog_color(dir: V3) -> [f32; 4] {
    let s = sky_color([dir[0], 0.02, dir[2]]);
    [s[0] * 0.92, s[1] * 0.9, s[2] * 0.95, 1.0]
}

pub struct World {
    sky: Vec<Vtx>,
}

impl World {
    pub fn new() -> World {
        // a dome of rings, camera-relative, radius 900
        let rings = 7;
        let segs = 24;
        let r = 900.0;
        let mut pts: Vec<Vec<(V3, u32)>> = Vec::new();
        for i in 0..=rings {
            let el = -0.08 + (i as f32 / rings as f32).powf(1.6) * (std::f32::consts::FRAC_PI_2 + 0.08);
            let mut ring = Vec::new();
            for j in 0..=segs {
                let az = j as f32 / segs as f32 * std::f32::consts::TAU;
                let d = [el.cos() * az.cos(), el.sin(), el.cos() * az.sin()];
                let col = sky_color(d);
                ring.push((c::mul(d, r), rgba(col[0], col[1], col[2], 1.0)));
            }
            pts.push(ring);
        }
        let mut sky = Vec::new();
        for i in 0..rings {
            for j in 0..segs {
                let q = [pts[i][j], pts[i][j + 1], pts[i + 1][j + 1], pts[i + 1][j]];
                for k in [0, 1, 2, 0, 2, 3] {
                    sky.push(Vtx { p: q[k].0, uv: [0.0, 0.0], c: q[k].1 });
                }
            }
        }
        World { sky }
    }

    /// Sky, sun and skyline, drawn first with a camera-relative matrix.
    pub fn draw_sky(&self, g: &mut Gfx, vp_rot: &Mat4, cam: V3, skyline: &Texture, glow: &Texture, t: f32) {
        g.pass(Pass::Color, vp_rot);
        g.b().state(cmd::STATE_DEPTH_TEST, cmd::DEPTH_OFF).state(cmd::STATE_DEPTH_WRITE, 0);
        let sky = self.sky.clone();
        g.tris(&sky);

        // the sun
        let sun = c::mul(c::norm(SUN), 800.0);
        let up = [0.0, 1.0, 0.0];
        let side = c::norm(c::cross(c::norm(SUN), up));
        let up2 = c::norm(c::cross(side, c::norm(SUN)));
        let mut v = Vec::new();
        for (size, col) in [(260.0, rgba(1.0, 0.55, 0.3, 0.55)), (70.0, rgba(1.0, 0.92, 0.75, 1.0))] {
            sprite(&mut v, sun, side, up2, size, col);
        }
        g.pass(Pass::Add, vp_rot);
        g.set_fog(5000.0, 6000.0);
        g.pass(Pass::Add, vp_rot);
        g.b().state(cmd::STATE_DEPTH_TEST, cmd::DEPTH_OFF);
        glow.bind(g.b(), 0, cmd::TEX_BILINEAR | cmd::TEX_CLAMP_U | cmd::TEX_CLAMP_V);
        g.tris(&v);

        // the skyline ring, hazed towards the horizon
        let ring_r = 760.0;
        let base = -2.0 - cam[1];
        let top = base + 110.0;
        let segs = 32;
        let mut v = Vec::new();
        let haze = fog_color([1.0, 0.0, 0.0]);
        let _ = t;
        for j in 0..segs {
            let a0 = j as f32 / segs as f32 * std::f32::consts::TAU;
            let a1 = (j + 1) as f32 / segs as f32 * std::f32::consts::TAU;
            let p = |a: f32, y: f32| [a.cos() * ring_r, y, a.sin() * ring_r];
            let u0 = j as f32 / segs as f32 * 6.0;
            let u1 = (j + 1) as f32 / segs as f32 * 6.0;
            let d = [((a0 + a1) * 0.5).cos(), 0.0, ((a0 + a1) * 0.5).sin()];
            let col = fog_color(d);
            let cl = rgba(0.45 + col[0] * 0.4, 0.4 + col[1] * 0.4, 0.5 + col[2] * 0.35, 1.0);
            let _ = haze;
            let q = [
                Vtx { p: p(a0, base), uv: [u0, 1.0], c: cl },
                Vtx { p: p(a1, base), uv: [u1, 1.0], c: cl },
                Vtx { p: p(a1, top), uv: [u1, 0.0], c: cl },
                Vtx { p: p(a0, top), uv: [u0, 0.0], c: cl },
            ];
            for k in [0, 1, 2, 0, 2, 3] {
                v.push(q[k]);
            }
        }
        g.set_fog(5000.0, 6000.0);
        g.pass(Pass::World, vp_rot);
        g.b().state(cmd::STATE_DEPTH_TEST, cmd::DEPTH_OFF).state(cmd::STATE_DEPTH_WRITE, 0).state(cmd::STATE_BLEND, cmd::BLEND_ALPHA);
        skyline.bind(g.b(), 0, cmd::TEX_BILINEAR | cmd::TEX_CLAMP_V);
        g.tris(&v);
    }

    /// Ground and water tiles around the camera.
    pub fn draw_ground(&self, g: &mut Gfx, vp: &Mat4, cam: V3, ground: &Texture, water: &Texture, t: f32, fog_end: f32) {
        let tile = 75.0;
        let n = 12;
        let cx = (cam[0] / tile).floor() * tile;
        let cz = ((cam[2] - WATER_EDGE) / tile).floor() * tile + WATER_EDGE;
        let mut land = Vec::new();
        let mut sea = Vec::new();
        let gc = rgba(0.42, 0.4, 0.5, 1.0);
        let wc = rgba(0.75, 0.7, 0.9, 1.0);
        for i in -n..n {
            for j in -n..n {
                let x0 = cx + i as f32 * tile;
                let z0 = cz + j as f32 * tile;
                let dx = (x0 + tile * 0.5 - cam[0]).abs().max((z0 + tile * 0.5 - cam[2]).abs());
                if dx > fog_end + tile {
                    continue;
                }
                let water = z0 + tile * 0.5 < WATER_EDGE;
                let y = if water { -2.6 } else { -2.0 };
                let s = if water { 1.0 / 40.0 } else { 1.0 / 16.0 };
                let col = if water { wc } else { gc };
                let q = [
                    Vtx { p: [x0, y, z0], uv: [x0 * s, z0 * s], c: col },
                    Vtx { p: [x0 + tile, y, z0], uv: [(x0 + tile) * s, z0 * s], c: col },
                    Vtx { p: [x0 + tile, y, z0 + tile], uv: [(x0 + tile) * s, (z0 + tile) * s], c: col },
                    Vtx { p: [x0, y, z0 + tile], uv: [x0 * s, (z0 + tile) * s], c: col },
                ];
                let out = if water { &mut sea } else { &mut land };
                for k in [0, 1, 2, 0, 2, 3] {
                    out.push(q[k]);
                }
            }
        }
        g.pass(Pass::World, vp);
        g.scroll(0.0, 0.0);
        ground.bind(g.b(), 0, cmd::TEX_BILINEAR);
        g.tris(&land);
        g.scroll(t * 0.02, t * 0.035);
        water.bind(g.b(), 0, cmd::TEX_BILINEAR);
        g.tris(&sea);
        g.scroll(0.0, 0.0);
    }
}

/// A camera-facing square.
pub fn sprite(out: &mut Vec<Vtx>, p: V3, right: V3, up: V3, size: f32, col: u32) {
    let r = c::mul(right, size * 0.5);
    let u = c::mul(up, size * 0.5);
    let q = [
        Vtx { p: c::sub(c::sub(p, r), u), uv: [0.0, 1.0], c: col },
        Vtx { p: c::sub(c::add(p, r), u), uv: [1.0, 1.0], c: col },
        Vtx { p: c::add(c::add(p, r), u), uv: [1.0, 0.0], c: col },
        Vtx { p: c::add(c::sub(p, r), u), uv: [0.0, 0.0], c: col },
    ];
    for k in [0, 1, 2, 0, 2, 3] {
        out.push(q[k]);
    }
}

/// A streak from `a` to `b`, facing the camera, `w` wide.
pub fn streak(out: &mut Vec<Vtx>, a: V3, b: V3, cam: V3, w: f32, ca: u32, cb: u32) {
    let dir = c::sub(b, a);
    let side = c::mul(c::norm(c::cross(dir, c::sub(a, cam))), w * 0.5);
    let q = [
        Vtx { p: c::sub(a, side), uv: [0.0, 0.5], c: ca },
        Vtx { p: c::add(a, side), uv: [1.0, 0.5], c: ca },
        Vtx { p: c::add(b, side), uv: [1.0, 0.5], c: cb },
        Vtx { p: c::sub(b, side), uv: [0.0, 0.5], c: cb },
    ];
    for k in [0, 1, 2, 0, 2, 3] {
        out.push(q[k]);
    }
}
