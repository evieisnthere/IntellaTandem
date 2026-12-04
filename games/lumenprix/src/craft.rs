//! The craft: a sleek hover-racer model and the arcade handling.
//!
//! Craft move in track coordinates: distance along the loop, lateral offset
//! and a heading relative to the track. The track turning under a craft
//! rotates its relative heading, so the pilot has to steer through corners;
//! velocity lags heading by the craft's grip, and the air brakes (L1/R1)
//! trade grip for a sharper turn: a drift.

use common::{self as c, Path, V3};

use crate::gfx::{rgba, CVtx};

pub const TOP_SPEED: f32 = 150.0;
pub const BOOST_SPEED: f32 = 205.0;
pub const HOVER: f32 = 1.0;

#[derive(Clone, Copy, Default)]
pub struct Controls {
    /// -1 left .. 1 right
    pub steer: f32,
    pub throttle: f32,
    pub brake: f32,
    /// -1 left air brake, 1 right, 0 none
    pub drift: f32,
}

#[derive(Clone)]
pub struct Craft {
    /// distance along the loop (total, counting laps)
    pub dist: f32,
    pub x: f32,
    pub speed: f32,
    /// heading relative to the track (radians, + right)
    pub yaw: f32,
    /// velocity direction relative to the track
    pub vang: f32,
    pub roll: f32,
    pub boost: f32,
    pub scrape: f32,
    pub color: [f32; 3],
    pub name: &'static str,
    pub finished: Option<f32>,
    pub last_pad: i64,
    pub throttle: f32,
}

impl Craft {
    pub fn new(name: &'static str, color: [f32; 3], dist: f32, x: f32) -> Craft {
        Craft { dist, x, speed: 0.0, yaw: 0.0, vang: 0.0, roll: 0.0, boost: 0.0, scrape: 0.0, color, name, finished: None, last_pad: -1, throttle: 0.0 }
    }

    /// Track curvature (+ = turning right) at a distance.
    pub fn curvature(path: &Path, d: f32) -> f32 {
        let a = path.eval(d - 4.0);
        let b = path.eval(d + 4.0);
        c::dot(c::sub(b.fwd, a.fwd), a.right) / 8.0
    }

    pub fn step(&mut self, path: &Path, ctl: Controls, dt: f32) {
        self.throttle = ctl.throttle;
        let s = path.eval(self.dist);
        let k = Self::curvature(path, self.dist);
        let drifting = ctl.drift != 0.0;

        // speed
        let boosting = self.boost > 0.0;
        let vmax = if boosting { BOOST_SPEED } else { TOP_SPEED };
        let accel = if boosting { 95.0 } else { 52.0 * (1.0 - (self.speed / vmax).powi(2)).max(0.0) + 4.0 };
        self.speed += ctl.throttle * accel * dt;
        self.speed -= ctl.brake * 70.0 * dt;
        self.speed -= (0.012 * self.speed + 0.00018 * self.speed * self.speed) * dt * if ctl.throttle > 0.0 { 0.4 } else { 3.0 };
        if self.speed > vmax {
            self.speed -= (self.speed - vmax) * dt * 1.5;
        }
        if drifting {
            self.speed -= self.speed * 0.07 * dt;
        }
        self.speed = self.speed.max(0.0);
        self.boost = (self.boost - dt).max(0.0);

        // steering
        let speed_f = (self.speed / 40.0).min(1.0);
        let mut turn = ctl.steer * (1.5 - 0.5 * (self.speed / TOP_SPEED).min(1.3)) * speed_f;
        if drifting {
            turn += ctl.drift * 0.75 * speed_f;
        }
        let along = self.speed * self.vang.cos();
        let track_turn = k * along;
        self.yaw += (turn - track_turn) * dt;
        self.yaw = self.yaw.clamp(-1.1, 1.1);
        // velocity follows heading by grip
        let grip = if drifting { 1.6 } else { 7.5 };
        self.vang -= track_turn * dt;
        self.vang += (self.yaw - self.vang) * (grip * dt).min(1.0);
        // without input the craft keeps its heading (the track turns away
        // under it), with just a little settling so a tap doesn't linger
        if ctl.steer == 0.0 && !drifting {
            self.yaw -= self.yaw * (0.25 * dt).min(1.0);
        }

        self.dist += self.speed * self.vang.cos() * dt;
        self.x += self.speed * self.vang.sin() * dt;

        // barriers
        let half = s.width * 0.5 - 1.4;
        self.scrape = (self.scrape - dt).max(0.0);
        if self.x.abs() > half {
            let side = self.x.signum();
            self.x = side * half;
            // how squarely we're moving into the barrier
            let into = (self.vang.sin() * side).max(0.0);
            if into > 0.02 {
                // an impact: lose speed by how square it was, bounce off
                self.speed *= 1.0 - (into * 1.6).min(0.7);
                self.vang = -self.vang * 0.3;
                self.scrape = 0.25;
            } else {
                // sliding along it
                self.speed -= self.speed * 1.1 * dt;
                self.scrape = self.scrape.max(0.1);
            }
            // turn the nose off the barrier so grip doesn't steer us back in
            if self.yaw * side > 0.0 {
                self.yaw = -side * 0.03;
            }
            if self.vang * side > 0.0 {
                self.vang = 0.0;
            }
        }

        // boost pads
        let i = (self.dist.rem_euclid(path.length()) / c::STEP) as usize;
        let si = path.at(i as isize);
        if c::boost_pad(i, si.flags) && self.x.abs() < c::PAD_HALF_WIDTH && self.last_pad != (i / 16) as i64 {
            self.last_pad = (i / 16) as i64;
            self.boost = 1.3;
            // pads chain, but only up to a little past boost speed
            self.speed = (self.speed.max(TOP_SPEED * 0.9) + 18.0).min(BOOST_SPEED + 8.0).max(self.speed.min(BOOST_SPEED + 8.0));
        }

        let target_roll = -(ctl.steer * 0.32 + ctl.drift * 0.25) - (self.yaw - self.vang) * 0.6;
        self.roll += (target_roll - self.roll) * (6.0 * dt).min(1.0);
    }

    /// World position and basis (right, up, forward).
    pub fn frame(&self, path: &Path, t: f32) -> (V3, V3, V3, V3) {
        let s = path.eval(self.dist);
        let hover = HOVER + (t * 3.1 + self.x).sin() * 0.06;
        let pos = c::add(c::add(s.pos, c::mul(s.right, self.x)), c::mul(s.up, hover));
        let (sy, cy) = self.yaw.sin_cos();
        let fwd = c::norm(c::add(c::mul(s.fwd, cy), c::mul(s.right, sy)));
        let right0 = c::norm(c::cross(fwd, s.up));
        let (sr, cr) = self.roll.sin_cos();
        let right = c::norm(c::add(c::mul(right0, cr), c::mul(s.up, -sr)));
        let up = c::norm(c::cross(right, fwd));
        (pos, right, up, fwd)
    }

    pub fn kmh(&self) -> f32 {
        self.speed * 3.6
    }
}

/// The craft model: flat-shaded triangles, nose towards -z (model space:
/// x right, y up, z back), livery uv from above.
pub fn model() -> Vec<CVtx> {
    let p = |x: f32, y: f32, z: f32| [x, y, z];
    let nose = p(0.0, 0.12, -4.4);
    let cab_f = p(0.0, 0.62, -1.2);
    let cab_t = p(0.0, 0.8, 0.2);
    let tail = p(0.0, 0.6, 2.0);
    let sl = p(-0.95, 0.28, -0.6);
    let sr = p(0.95, 0.28, -0.6);
    let rl = p(-0.85, 0.32, 2.1);
    let rr = p(0.85, 0.32, 2.1);
    let bot_f = p(0.0, -0.18, -2.4);
    let bot_r = p(0.0, -0.2, 1.8);
    let bl = p(-0.7, -0.05, 1.0);
    let br = p(0.7, -0.05, 1.0);
    // side pods
    let wl_f = p(-1.0, 0.18, -1.6);
    let wl_t = p(-2.25, 0.08, 1.5);
    let wl_r = p(-1.05, 0.22, 2.3);
    let wr_f = p(1.0, 0.18, -1.6);
    let wr_t = p(2.25, 0.08, 1.5);
    let wr_r = p(1.05, 0.22, 2.3);
    let fin_t = p(0.0, 1.35, 2.4);

    let body = rgba(1.0, 1.0, 1.0, 1.0);
    let glass = rgba(0.12, 0.14, 0.22, 1.0);
    let dark = rgba(0.3, 0.3, 0.35, 1.0);
    let tris: Vec<([V3; 3], u32)> = vec![
        // top body
        ([nose, sl, cab_f], body),
        ([nose, cab_f, sr], body),
        ([sl, cab_t, cab_f], glass),
        ([sr, cab_f, cab_t], glass),
        ([sl, rl, cab_t], body),
        ([sr, cab_t, rr], body),
        ([cab_t, rl, tail], body),
        ([cab_t, tail, rr], body),
        ([rl, rr, tail], dark),
        // underside
        ([nose, bot_f, sl], dark),
        ([nose, sr, bot_f], dark),
        ([sl, bot_f, bl], dark),
        ([sr, br, bot_f], dark),
        ([bl, bot_f, bot_r], dark),
        ([br, bot_r, bot_f], dark),
        ([sl, bl, rl], body),
        ([sr, rr, br], body),
        ([bl, bot_r, rl], dark),
        ([br, rr, bot_r], dark),
        ([rl, bot_r, rr], dark),
        // pods
        ([wl_f, wl_t, wl_r], body),
        ([wl_f, wl_r, sl], body),
        ([wr_f, wr_r, wr_t], body),
        ([wr_f, sr, wr_r], body),
        ([wl_f, sl, nose], body),
        ([wr_f, nose, sr], body),
        // fin
        ([cab_t, fin_t, tail], body),
        ([cab_t, tail, fin_t], body),
    ];
    let mut out = Vec::new();
    for (t, col) in tris {
        // outward normal: make it point away from the body centre
        let mut n = c::norm(c::cross(c::sub(t[1], t[0]), c::sub(t[2], t[0])));
        let centre = c::mul(c::add(c::add(t[0], t[1]), t[2]), 1.0 / 3.0);
        if c::dot(n, c::sub(centre, [0.0, 0.25, 0.0])) < 0.0 && t[0][0].abs() + t[1][0].abs() + t[2][0].abs() > 0.01 {
            n = c::mul(n, -1.0);
        }
        for v in t {
            out.push(CVtx { p: v, uv: [v[0] / 4.6 + 0.5, v[2] / 7.0 + 0.6], c: col, n });
        }
    }
    out
}

/// Where the engine glows sit (model space).
pub const ENGINES: [V3; 2] = [[-0.45, 0.32, 2.15], [0.45, 0.32, 2.15]];
