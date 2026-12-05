//! The marble: rolling, steering, jumping, ramps, boost pads, and the two
//! ways a run ends (hitting a block, falling off).

use tandem::math::{vec3, Vec3};

use crate::track::{target_speed, Kind, Track, THICK};

pub const R: f32 = 0.5;
const GRAVITY: f32 = 26.0;
const STEER: f32 = 40.0;
const JUMP: f32 = 9.5;

#[derive(Clone, Copy, Default)]
pub struct Input {
    /// -1 (left) .. 1 (right)
    pub steer: f32,
    pub jump: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Event {
    /// Touched down after flying, with this much impact speed.
    Land(f32),
    Jump,
    Boost,
    Crash,
    Fell,
}

#[derive(Clone, Copy)]
pub struct Ball {
    pub p: Vec3,
    pub v: Vec3,
    pub grounded: bool,
    /// Time since leaving the ground (jumps are allowed just after).
    pub air: f32,
    pub boost: f32,
    /// Rolling angles for drawing (about x and z).
    pub roll: [f32; 2],
}

impl Ball {
    pub fn new(track: &Track) -> Ball {
        let y = track.surface(0.0, 2.0).map(|s| s.0).unwrap_or(0.0);
        Ball { p: vec3(0.0, y + R, -2.0), v: vec3(0.0, 0.0, -8.0), grounded: true, air: 0.0, boost: 0.0, roll: [0.0, 0.0] }
    }

    pub fn d(&self) -> f32 {
        -self.p.z
    }

    pub fn speed(&self) -> f32 {
        -self.v.z
    }

    /// One fixed step. Returns what happened.
    pub fn step(&mut self, track: &Track, inp: Input, dt: f32, out: &mut Vec<Event>) {
        let was = self.grounded;
        // steering, with grip on the ground and a little air control
        let steer = inp.steer.clamp(-1.0, 1.0);
        self.v.x += steer * STEER * if was { 1.0 } else { 0.55 } * dt;
        self.v.x *= 1.0 - if was { 3.2 } else { 1.0 } * dt;
        // the run pulls you along; boost pads push harder for a while
        self.boost = (self.boost - dt).max(0.0);
        let target = target_speed(self.d()) + if self.boost > 0.0 { 12.0 } else { 0.0 };
        let mut vf = self.speed();
        vf += (target - vf) * if was { 1.4 } else { 0.25 } * dt;
        self.v.z = -vf;
        if inp.jump && (was || self.air < 0.12) {
            self.v.y = self.v.y.max(0.0) + JUMP;
            self.grounded = false;
            self.air = 1.0;
            out.push(Event::Jump);
        }
        self.v.y -= GRAVITY * dt;
        self.p = self.p + self.v * dt;
        self.roll[0] -= vf * dt / R;
        self.roll[1] -= self.v.x * dt / R;

        let d = self.d();
        let mut grounded = false;
        if let Some((gy, rise, kind)) = track.surface(self.p.x, d) {
            // normal of y = f(d) with z = -d
            let n = vec3(0.0, 1.0, rise).normalize();
            let pen = gy + R - self.p.y;
            let snap = if was && self.v.y < 4.0 { 0.2 + vf * dt * 0.6 } else { 0.0 };
            if pen > -snap && pen < R + 0.8 {
                self.p.y = gy + R;
                let vn = self.v.dot(n);
                if vn < 0.0 || was {
                    let bounce = if vn < -5.0 && vn > -11.0 { 0.12 } else { 0.0 };
                    self.v = self.v - n * (vn * (1.0 + bounce));
                    if !was && vn < -2.0 {
                        out.push(Event::Land(-vn));
                    }
                    grounded = bounce == 0.0;
                }
                if kind == Kind::Boost && self.boost < 1.2 {
                    self.boost = 1.6;
                    out.push(Event::Boost);
                }
            } else if pen >= R + 0.8 && pen < R + 0.8 + THICK + R {
                // into the front edge of a tile: flew short
                out.push(Event::Crash);
            }
        }
        self.grounded = grounded;
        self.air = if grounded { 0.0 } else { self.air + dt };
        if track.hits_block(self.p, R) {
            out.push(Event::Crash);
        }
        if self.p.y < track.base_at(d) - 28.0 {
            out.push(Event::Fell);
        }
    }
}

/// Steers for the safe lane a little way ahead: the title screen's attract
/// mode, and the tests' proof that a track can be played.
pub fn autopilot(b: &Ball, track: &Track) -> Input {
    let look = b.d() + (b.speed() * 0.35).max(4.0);
    let want = track.safe_x(look);
    let near = track.safe_x(b.d() + 1.5);
    // aim at the near lane until it's reached, then the far one
    let aim = if (b.p.x - near).abs() > 0.5 { near } else { want };
    let steer = ((aim - b.p.x) * 1.6 - b.v.x * 0.16).clamp(-1.0, 1.0);
    Input { steer, jump: false }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn autopilot_survives() {
        for seed in [3u32, 1234, 777, 4242, 5, 6, 99, 31337] {
            let mut t = Track::new(seed);
            let mut b = Ball::new(&t);
            let mut ev = Vec::new();
            let dt = 1.0 / 120.0;
            let mut steps = 0;
            while b.d() < 5000.0 {
                t.ensure(b.d());
                let _ = t.retire(b.d());
                let inp = autopilot(&b, &t);
                ev.clear();
                b.step(&t, inp, dt, &mut ev);
                for e in &ev {
                    assert!(!matches!(e, Event::Crash | Event::Fell), "seed {seed}: {e:?} at {:.0} m (x {:.1}, safe {:.1})", b.d(), b.p.x, t.safe_x(b.d()));
                }
                steps += 1;
                assert!(steps < 120 * 600, "stalled");
            }
        }
    }
}

#[cfg(test)]
mod debug {
    use super::*;
    #[test]
    #[ignore]
    fn dump() {
        let seed: u32 = std::env::var("SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(3);
        let mut t = Track::new(seed);
        let mut b = Ball::new(&t);
        let mut ev = Vec::new();
        let dt = 1.0 / 120.0;
        let mut trail = Vec::new();
        loop {
            t.ensure(b.d());
            let inp = autopilot(&b, &t);
            ev.clear();
            b.step(&t, inp, dt, &mut ev);
            trail.push((b.d(), b.p.x, b.p.y, b.grounded, b.v.y));
            if ev.iter().any(|e| matches!(e, Event::Crash | Event::Fell)) {
                println!("{:?} at d {:.2} x {:.2} y {:.2} block {}", ev, b.d(), b.p.x, b.p.y, t.hits_block(b.p, R));
                break;
            }
        }
        let n0 = ((b.d() - std::env::var("BACK").ok().and_then(|s| s.parse::<f32>().ok()).unwrap_or(20.0)) / 2.0) as u64;
        for n in n0..n0 + 20 {
            let Some(r) = t.row(n) else { continue };
            let s: String = (-6..=6).map(|l| match r.cell(l) { None => ' ', Some(c) => match c.kind { Kind::Block => '#', Kind::Boost => '>', _ => if l == r.safe { 'o' } else { '.' } } }).collect();
            let c = r.cell(r.safe).map(|c| (c.y0, c.y1)).unwrap_or((0.0, 0.0));
            println!("{n:4} |{s}| base {:.2} safe y {:.2}->{:.2}{}", r.base, c.0, c.1, if r.gap { " gap" } else { "" });
        }
        for p in trail.iter().rev().take(std::env::var("TRAIL").ok().and_then(|s| s.parse().ok()).unwrap_or(240)).step_by(12).collect::<Vec<_>>().iter().rev() {
            println!("d {:.1} x {:.2} y {:.2} g {} vy {:.1}", p.0, p.1, p.2, p.3, p.4);
        }
    }
}
