//! The world model: solids (boxes and cylinders, some moving), the things
//! in a level (bits, capsules, the core, checkpoints, bugs, hazards, gates,
//! hints), and collision for Pip.

use tandem::math::{vec3, Mat4, Vec3};

use crate::gfx::{rgba, Light};
use crate::mesh::Map;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mat {
    Pcb,
    /// A chip top: atlas cell 0-3.
    Chip(u8),
    Metal,
    Panel,
    Tile,
    Disc,
    Stripes,
}

impl Mat {
    pub const COUNT: usize = 7;
    pub fn index(self) -> usize {
        match self {
            Mat::Pcb => 0,
            Mat::Chip(_) => 1,
            Mat::Metal => 2,
            Mat::Panel => 3,
            Mat::Tile => 4,
            Mat::Disc => 5,
            Mat::Stripes => 6,
        }
    }

    pub fn map(self) -> Map {
        match self {
            Mat::Chip(k) => {
                let (u, v) = ((k % 2) as f32 * 0.5, (k / 2) as f32 * 0.5);
                Map { scale: 0.25, top: Some([u, v, u + 0.5, v + 0.5]) }
            }
            Mat::Tile => Map { scale: 0.5, top: Some([0.0, 0.0, 1.0, 1.0]) },
            Mat::Pcb => Map { scale: 0.08, top: None },
            Mat::Metal => Map { scale: 0.5, top: None },
            Mat::Panel => Map { scale: 0.35, top: None },
            Mat::Disc => Map { scale: 0.2, top: None },
            Mat::Stripes => Map { scale: 0.6, top: None },
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Shape {
    /// Half sizes in x and z (before yaw), height below the top.
    Box { hx: f32, hz: f32, h: f32 },
    /// Radius and height below the top; `segs` 3 draws a triangular prism.
    Cyl { r: f32, h: f32, segs: u8 },
    /// A box whose top slopes along its local z: the top-centre is at the
    /// solid's y, rising by `rise` from -hz to +hz. `h` is the depth below
    /// the low end.
    Ramp { hx: f32, hz: f32, h: f32, rise: f32 },
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Motion {
    Static,
    /// Eases back and forth between the base position and base + `off`.
    Slide { off: Vec3, period: f32, phase: f32 },
    /// Rises by `amp` on the music's beat, every `every` beats.
    Beat { amp: f32, every: f32, phase: f32 },
    /// Turns about its own vertical axis (radians per second).
    Spin { rate: f32 },
    /// Circles a centre.
    Orbit { centre: Vec3, radius: f32, rate: f32, phase: f32 },
    /// Bobs up and down gently.
    Bob { amp: f32, period: f32, phase: f32 },
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Solid,
    /// Launches Pip upwards at this speed.
    Bounce(f32),
    /// Solid but nearly invisible: shown on the controller's LCD.
    Ghost,
    /// A tile of the paint floor (index into Level::paint).
    Paint(u16),
    /// Present only once the paint floor is finished.
    Bridge(u16),
    /// Flings the marble along the solid's +z at this speed.
    Boost(f32),
}

#[derive(Clone, Debug)]
pub struct Solid {
    pub base: Vec3,
    pub base_yaw: f32,
    pub shape: Shape,
    pub motion: Motion,
    pub kind: Kind,
    pub mat: Mat,
    pub color: u32,
    /// Current and previous transforms.
    pub pos: Vec3,
    pub yaw: f32,
    pub prev_pos: Vec3,
    pub prev_yaw: f32,
    pub active: bool,
    /// Squash when stood on (bounce pads), 0..1.
    pub squash: f32,
}

impl Solid {
    pub fn dynamic(&self) -> bool {
        self.motion != Motion::Static || matches!(self.kind, Kind::Paint(_) | Kind::Bridge(_) | Kind::Bounce(_) | Kind::Ghost)
    }

    pub fn top(&self) -> f32 {
        self.pos.y
    }

    pub fn height(&self) -> f32 {
        match self.shape {
            Shape::Box { h, .. } | Shape::Cyl { h, .. } => h,
            Shape::Ramp { h, rise, .. } => h + rise.abs(),
        }
    }

    /// The highest point of the top.
    pub fn peak(&self) -> f32 {
        match self.shape {
            Shape::Ramp { rise, .. } => self.pos.y + rise.abs() * 0.5,
            _ => self.pos.y,
        }
    }

    pub fn bottom(&self) -> f32 {
        self.peak() - self.height()
    }

    /// The top's height above the point (x/z).
    pub fn surface(&self, p: Vec3) -> f32 {
        match self.shape {
            Shape::Ramp { hz, rise, .. } => {
                let (_, lz) = self.local(p);
                self.pos.y + rise * (lz.clamp(-hz, hz) / (2.0 * hz))
            }
            _ => self.pos.y,
        }
    }

    /// The top's normal at the point.
    pub fn normal(&self) -> Vec3 {
        match self.shape {
            Shape::Ramp { hz, rise, .. } => {
                let k = rise / (2.0 * hz);
                let (wx, wz) = self.to_world(0.0, -k);
                vec3(wx, 1.0, wz).normalize()
            }
            _ => Vec3::UP,
        }
    }

    /// The solid's local +z in the world.
    pub fn forward(&self) -> Vec3 {
        let (x, z) = self.to_world(0.0, 1.0);
        vec3(x, 0.0, z)
    }

    /// The transform at time `t` (beat time in beats for Beat motion).
    pub fn eval(&self, t: f32, beat: f32) -> (Vec3, f32) {
        match self.motion {
            Motion::Static => (self.base, self.base_yaw),
            Motion::Slide { off, period, phase } => {
                let x = ((t / period + phase) * std::f32::consts::TAU).sin() * 0.5 + 0.5;
                let e = x * x * (3.0 - 2.0 * x);
                (self.base + off * e, self.base_yaw)
            }
            Motion::Beat { amp, every, phase } => {
                // up quickly on the beat, hold, then settle back
                let b = ((beat + phase) / every).fract() * every;
                let up = if b < 0.15 { b / 0.15 } else if b < every * 0.6 { 1.0 } else { (1.0 - (b - every * 0.6) / (every * 0.4)).max(0.0) };
                let e = up * up * (3.0 - 2.0 * up);
                (self.base + vec3(0.0, amp * e, 0.0), self.base_yaw)
            }
            Motion::Spin { rate } => (self.base, self.base_yaw + rate * t),
            Motion::Orbit { centre, radius, rate, phase } => {
                let a = rate * t + phase;
                (vec3(centre.x + a.cos() * radius, self.base.y, centre.z + a.sin() * radius), self.base_yaw - a)
            }
            Motion::Bob { amp, period, phase } => {
                let y = ((t / period + phase) * std::f32::consts::TAU).sin() * amp;
                (self.base + vec3(0.0, y, 0.0), self.base_yaw)
            }
        }
    }

    pub fn matrix(&self) -> Mat4 {
        let squash = 1.0 - self.squash * 0.25;
        Mat4::translate(self.pos) * Mat4::rotate_y(self.yaw) * Mat4::scale(vec3(1.0, squash, 1.0))
    }

    /// A world point carried by this solid's latest move.
    pub fn carry(&self, p: Vec3) -> Vec3 {
        let local = p - self.prev_pos;
        let d = self.yaw - self.prev_yaw;
        let (s, c) = d.sin_cos();
        let rx = local.x * c + local.z * s;
        let rz = -local.x * s + local.z * c;
        self.pos + vec3(rx, local.y, rz)
    }

    /// The point's position in the solid's frame (x/z only).
    fn local(&self, p: Vec3) -> (f32, f32) {
        let d = p - self.pos;
        let (s, c) = self.yaw.sin_cos();
        // inverse of rotate_y(yaw)
        (d.x * c - d.z * s, d.x * s + d.z * c)
    }

    fn to_world(&self, lx: f32, lz: f32) -> (f32, f32) {
        let (s, c) = self.yaw.sin_cos();
        (lx * c + lz * s, -lx * s + lz * c)
    }

    /// Whether the column at (x, z) is over this solid's top (with a margin).
    pub fn covers(&self, p: Vec3, margin: f32) -> bool {
        match self.shape {
            Shape::Box { hx, hz, .. } | Shape::Ramp { hx, hz, .. } => {
                let (lx, lz) = self.local(p);
                lx.abs() <= hx + margin && lz.abs() <= hz + margin
            }
            Shape::Cyl { r, segs, .. } => {
                let r = if segs <= 3 { r * 0.62 } else { r };
                let d = p - self.pos;
                d.x * d.x + d.z * d.z <= (r + margin) * (r + margin)
            }
        }
    }

    /// Horizontal push to move a circle (radius pr) at p out of this solid,
    /// or None when they don't overlap.
    fn push_out(&self, p: Vec3, pr: f32) -> Option<(f32, f32)> {
        match self.shape {
            Shape::Box { hx, hz, .. } | Shape::Ramp { hx, hz, .. } => {
                let (lx, lz) = self.local(p);
                let (qx, qz) = (lx.clamp(-hx, hx), lz.clamp(-hz, hz));
                let (dx, dz) = (lx - qx, lz - qz);
                let d2 = dx * dx + dz * dz;
                if d2 >= pr * pr {
                    return None;
                }
                let (px, pz) = if d2 > 1e-8 {
                    let d = d2.sqrt();
                    (dx / d * (pr - d), dz / d * (pr - d))
                } else {
                    // centre inside: out through the nearest side
                    let ex = hx - lx.abs();
                    let ez = hz - lz.abs();
                    if ex < ez {
                        (lx.signum() * (ex + pr), 0.0)
                    } else {
                        (0.0, lz.signum() * (ez + pr))
                    }
                };
                Some(self.to_world(px, pz))
            }
            Shape::Cyl { r, segs, .. } => {
                let r = if segs <= 3 { r * 0.62 } else { r };
                let d = p - self.pos;
                let dist = (d.x * d.x + d.z * d.z).sqrt();
                if dist >= r + pr {
                    return None;
                }
                if dist < 1e-4 {
                    return Some((r + pr, 0.0));
                }
                let k = (r + pr - dist) / dist;
                Some((d.x * k, d.z * k))
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct Bit {
    pub pos: Vec3,
    /// Riding a solid: (solid, offset in its frame at time 0).
    pub on: Option<(usize, Vec3)>,
    pub taken: bool,
    /// Time since taken (for the sparkle).
    pub t: f32,
}

#[derive(Clone, Debug)]
pub struct Bug {
    pub a: Vec3,
    pub b: Vec3,
    pub speed: f32,
    pub pos: Vec3,
    pub dir: f32,
    pub alive: bool,
    /// Time since defeated (pop animation), or since spawn.
    pub t: f32,
    pub phase: f32,
}

#[derive(Clone, Debug)]
pub struct Hazard {
    /// The laser sled: a beam column that slides between a and b.
    pub a: Vec3,
    pub b: Vec3,
    pub period: f32,
    pub r: f32,
    pub h: f32,
    pub pos: Vec3,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Zone {
    Hub,
    Clock,
    Disc,
    Forge,
    Pad,
}

impl Zone {
    pub const ALL: [Zone; 4] = [Zone::Clock, Zone::Disc, Zone::Forge, Zone::Pad];
    pub fn index(self) -> usize {
        match self {
            Zone::Hub => 4,
            Zone::Clock => 0,
            Zone::Disc => 1,
            Zone::Forge => 2,
            Zone::Pad => 3,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Zone::Hub => "MAINBOARD",
            Zone::Clock => "CLOCK CORE",
            Zone::Disc => "DISC DRIVE",
            Zone::Forge => "LUMEN FORGE",
            Zone::Pad => "PAD PORT",
        }
    }
    pub fn song(self) -> &'static str {
        match self {
            Zone::Hub => "SND/MAINBOARD.ADP",
            Zone::Clock => "SND/CLOCK.ADP",
            Zone::Disc => "SND/DISC.ADP",
            Zone::Forge => "SND/FORGE.ADP",
            Zone::Pad => "SND/PADPORT.ADP",
        }
    }
    /// Bars in the song's loop (fixes its tempo; see the asset builder).
    pub fn bars(self) -> f32 {
        match self {
            Zone::Hub => 20.0,
            Zone::Clock => 24.0,
            Zone::Disc => 26.0,
            Zone::Forge => 28.0,
            Zone::Pad => 22.0,
        }
    }
    pub fn color(self) -> [f32; 3] {
        match self {
            Zone::Hub => [0.4, 1.0, 0.7],
            Zone::Clock => [1.0, 0.7, 0.25],
            Zone::Disc => [0.75, 0.55, 1.0],
            Zone::Forge => [1.0, 0.35, 0.5],
            Zone::Pad => [0.3, 0.85, 1.0],
        }
    }
}

pub struct Gate {
    pub pos: Vec3,
    pub zone: Zone,
}

pub struct Hint {
    pub pos: Vec3,
    pub radius: f32,
    pub text: &'static str,
}

/// Something drawn but not collided with.
pub enum Deco {
    /// A glowing trace on the floor (additive).
    Trace { a: Vec3, b: Vec3, w: f32, color: [f32; 3] },
    /// A light: a glow sprite.
    Lamp { pos: Vec3, size: f32, color: [f32; 3] },
    /// A static solid-looking prop (no collision): capacitor, resistor...
    Prop { top: Vec3, shape: Shape, mat: Mat, color: u32, yaw: f32 },
    /// A floating label in the world (the archive's names).
    Beam { pos: Vec3, h: f32, color: [f32; 3] },
}

pub struct Level {
    pub zone: Zone,
    pub light: Light,
    pub spawn: Vec3,
    pub spawn_yaw: f32,
    pub kill_y: f32,
    pub solids: Vec<Solid>,
    pub bits: Vec<Bit>,
    /// Artifact capsules: (artifact id, position, taken).
    pub capsules: Vec<(u8, Vec3, bool)>,
    pub core: Option<Vec3>,
    pub core_taken: bool,
    pub checkpoints: Vec<Vec3>,
    pub bugs: Vec<Bug>,
    pub hazards: Vec<Hazard>,
    pub gates: Vec<Gate>,
    pub hints: Vec<Hint>,
    pub deco: Vec<Deco>,
    /// Paint floor: painted flags; the bridge appears when all are set.
    pub paint: Vec<bool>,
    pub painted: bool,
    /// The sky's colours (top, horizon).
    pub sky: ([f32; 3], [f32; 3]),
    /// The camera's starting yaw.
    pub cam_yaw: f32,
    /// How fast the marble rolls on its own here (slopes and boosts go
    /// faster); hints and the archive slow it further so you can read.
    pub max_speed: f32,
    /// Extra places to slow down: (centre, radius).
    pub slow: Vec<(Vec3, f32)>,
    /// Marble runs: (start, finish) gates timed for a best time.
    pub runs: Vec<(Vec3, Vec3)>,
    /// Loose physics marbles.
    pub balls: Vec<crate::physics::Ball>,
    /// The Pad Port's bounce pads in button order (I, II, III, IV): they
    /// press down with the real controller's buttons.
    pub face_pads: Vec<usize>,
}

impl Level {
    pub fn new(zone: Zone, light: Light) -> Level {
        Level {
            zone,
            light,
            spawn: Vec3::ZERO,
            spawn_yaw: 0.0,
            kill_y: -20.0,
            solids: Vec::new(),
            bits: Vec::new(),
            capsules: Vec::new(),
            core: None,
            core_taken: false,
            checkpoints: Vec::new(),
            bugs: Vec::new(),
            hazards: Vec::new(),
            gates: Vec::new(),
            hints: Vec::new(),
            deco: Vec::new(),
            paint: Vec::new(),
            painted: false,
            sky: ([0.02, 0.04, 0.08], [0.06, 0.16, 0.2]),
            cam_yaw: 0.0,
            max_speed: 9.0,
            slow: Vec::new(),
            runs: Vec::new(),
            balls: Vec::new(),
            face_pads: Vec::new(),
        }
    }

    // ---- building

    pub fn add(&mut self, top: Vec3, shape: Shape, mat: Mat, color: [f32; 3]) -> usize {
        self.solids.push(Solid {
            base: top,
            base_yaw: 0.0,
            shape,
            motion: Motion::Static,
            kind: Kind::Solid,
            mat,
            color: rgba(color[0], color[1], color[2], 1.0),
            pos: top,
            yaw: 0.0,
            prev_pos: top,
            prev_yaw: 0.0,
            active: true,
            squash: 0.0,
        });
        self.solids.len() - 1
    }

    /// A box by its top-centre, half sizes and height.
    pub fn block(&mut self, top: Vec3, hx: f32, hz: f32, h: f32, mat: Mat, color: [f32; 3]) -> usize {
        self.add(top, Shape::Box { hx, hz, h }, mat, color)
    }

    pub fn cyl(&mut self, top: Vec3, r: f32, h: f32, mat: Mat, color: [f32; 3]) -> usize {
        self.add(top, Shape::Cyl { r, h, segs: 24 }, mat, color)
    }

    /// A ramp by its top-centre: rises `rise` along local +z (turn it with
    /// `yaw`).
    pub fn ramp(&mut self, top: Vec3, hx: f32, hz: f32, rise: f32, mat: Mat, color: [f32; 3]) -> usize {
        self.add(top, Shape::Ramp { hx, hz, h: 1.0, rise }, mat, color)
    }

    /// A walled chute: a ramp with rails on both sides. Returns the ramp.
    #[allow(clippy::too_many_arguments)]
    pub fn chute(&mut self, top: Vec3, yaw: f32, hx: f32, hz: f32, rise: f32, mat: Mat, color: [f32; 3], wall: [f32; 3]) -> usize {
        let i = self.ramp(top, hx, hz, rise, mat, color);
        self.yaw(i, yaw);
        for side in [-1.0f32, 1.0] {
            let (s, c) = yaw.sin_cos();
            let off = vec3(side * (hx + 0.2) * c, 0.0, -side * (hx + 0.2) * s);
            let w = self.add(top + off + vec3(0.0, 0.9, 0.0), Shape::Ramp { hx: 0.2, hz, h: 1.6, rise }, Mat::Metal, wall);
            self.yaw(w, yaw);
        }
        i
    }

    pub fn prism(&mut self, top: Vec3, r: f32, h: f32, mat: Mat, color: [f32; 3]) -> usize {
        self.add(top, Shape::Cyl { r, h, segs: 3 }, mat, color)
    }

    pub fn moving(&mut self, i: usize, m: Motion) -> usize {
        self.solids[i].motion = m;
        i
    }

    pub fn kind(&mut self, i: usize, k: Kind) -> usize {
        self.solids[i].kind = k;
        i
    }

    pub fn yaw(&mut self, i: usize, yaw: f32) -> usize {
        self.solids[i].base_yaw = yaw;
        self.solids[i].yaw = yaw;
        self.solids[i].prev_yaw = yaw;
        i
    }

    pub fn bit(&mut self, p: Vec3) {
        self.bits.push(Bit { pos: p, on: None, taken: false, t: 0.0 });
    }

    /// A bit riding a solid (offset from its top-centre, in its frame).
    pub fn bit_on(&mut self, solid: usize, off: Vec3) {
        let s = &self.solids[solid];
        self.bits.push(Bit { pos: s.base + off, on: Some((solid, off)), taken: false, t: 0.0 });
    }

    pub fn bit_line(&mut self, a: Vec3, b: Vec3, n: usize) {
        for k in 0..n {
            let t = if n == 1 { 0.5 } else { k as f32 / (n - 1) as f32 };
            self.bit(a.lerp(b, t));
        }
    }

    pub fn bit_ring(&mut self, c: Vec3, r: f32, n: usize) {
        for k in 0..n {
            let a = k as f32 / n as f32 * std::f32::consts::TAU;
            self.bit(c + vec3(a.cos() * r, 0.0, a.sin() * r));
        }
    }

    pub fn bug(&mut self, a: Vec3, b: Vec3, speed: f32) {
        let phase = (self.bugs.len() as f32 * 1.7).fract();
        self.bugs.push(Bug { a, b, speed, pos: a, dir: 1.0, alive: true, t: 0.0, phase });
    }

    pub fn hint(&mut self, pos: Vec3, radius: f32, text: &'static str) {
        self.hints.push(Hint { pos, radius, text });
    }

    pub fn lamp(&mut self, pos: Vec3, size: f32, color: [f32; 3]) {
        self.deco.push(Deco::Lamp { pos, size, color });
    }

    pub fn trace(&mut self, a: Vec3, b: Vec3, w: f32, color: [f32; 3]) {
        self.deco.push(Deco::Trace { a, b, w, color });
    }

    // ---- running

    /// Moves the solids to time `t` (and the music's beat).
    pub fn animate(&mut self, t: f32, beat: f32, dt: f32) {
        let painted = self.painted;
        for s in &mut self.solids {
            s.prev_pos = s.pos;
            s.prev_yaw = s.yaw;
            let (p, y) = s.eval(t, beat);
            s.pos = p;
            s.yaw = y;
            if let Kind::Bridge(_) = s.kind {
                s.active = painted;
            }
            s.squash = (s.squash - dt * 4.0).max(0.0);
        }
        // riders
        for b in &mut self.bits {
            if let Some((i, off)) = b.on {
                let s = &self.solids[i];
                let (sn, cs) = s.yaw.sin_cos();
                b.pos = s.pos + vec3(off.x * cs + off.z * sn, off.y, -off.x * sn + off.z * cs);
            }
        }
        for h in &mut self.hazards {
            let x = ((t / h.period) * std::f32::consts::TAU).sin() * 0.5 + 0.5;
            h.pos = h.a.lerp(h.b, x);
        }
    }

    /// The highest top under the point (for landing and shadows), ignoring
    /// solids whose top is above `max_y`.
    pub fn ground(&self, p: Vec3, max_y: f32) -> Option<(usize, f32)> {
        let mut best: Option<(usize, f32)> = None;
        for (i, s) in self.solids.iter().enumerate() {
            if !s.active || !s.covers(p, 0.0) {
                continue;
            }
            let top = s.surface(p);
            if top <= max_y && best.is_none_or(|b| top > b.1) {
                best = Some((i, top));
            }
        }
        best
    }
}

/// The result of moving Pip through the world for one step.
pub struct Contact {
    pub ground: Option<usize>,
    pub bonk: bool,
    pub wall: bool,
}

/// Resolves Pip's cylinder (feet at p, radius r, height h) against the
/// solids. `vy` is the vertical speed (landing needs it falling or still).
pub fn collide(level: &Level, p: &mut Vec3, vy: &mut f32, r: f32, h: f32, prev_y: f32) -> Contact {
    let mut c = Contact { ground: None, bonk: false, wall: false };
    for _ in 0..2 {
        for (i, s) in level.solids.iter().enumerate() {
            if !s.active {
                continue;
            }
            let top = s.surface(*p);
            let bottom = s.bottom();
            if p.y > top + 0.05 || p.y + h <= bottom {
                continue;
            }
            // feet near the top and coming down (or the top rose into us):
            // stand on it
            let was_above = prev_y >= top - 0.45 - (s.pos.y - s.prev_pos.y).max(0.0);
            if *vy <= 0.5 && was_above && s.covers(*p, r * 0.8) {
                p.y = top;
                if *vy < 0.0 {
                    *vy = 0.0;
                }
                c.ground = Some(i);
                continue;
            }
            // head into the underside
            if *vy > 0.0 && prev_y + h <= bottom + 0.2 && s.covers(*p, r * 0.3) {
                p.y = bottom - h;
                *vy = 0.0;
                c.bonk = true;
                continue;
            }
            if let Some((dx, dz)) = s.push_out(*p, r) {
                p.x += dx;
                p.z += dz;
                c.wall = true;
            }
        }
    }
    c
}
