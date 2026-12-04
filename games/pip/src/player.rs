//! Pip: a marble. The chrome shell rolls with the ground (momentum,
//! slopes, boost pads); Pip's visor face floats on the front, upright and
//! turned the way he's going, so he keeps his expressions. Jump, hold to
//! hover on little jets, and dash.

use tandem::math::{vec3, Mat4, Vec3};

use crate::gfx::{rgba, Gfx, Mesh, Pass};
use crate::mesh;
use crate::world::{self, Kind, Level};

pub const RADIUS: f32 = 0.5;
pub const HEIGHT: f32 = 1.0;
const ACCEL: f32 = 20.0;
const AIR_ACCEL: f32 = 9.0;
/// Rolling resistance with no input, and braking against the motion.
const ROLL_DRAG: f32 = 2.2;
/// Extra grip on the flat with the stick let go, so the marble can stop on
/// a small platform (slopes keep their pull).
const GRIP: f32 = 7.0;
const BRAKE: f32 = 26.0;
/// Gravity along slopes is a bit stronger than real: it's a marble run.
const GRAVITY: f32 = 30.0;
const SLOPE_PULL: f32 = 1.3;
const JUMP: f32 = 10.8;
const HOVER_TIME: f32 = 0.9;
const DASH_TIME: f32 = 0.35;
const DASH_SPEED: f32 = 15.0;
/// The fastest a marble goes.
const TERMINAL: f32 = 28.0;
/// Speed in reading areas.
pub const SLOW_SPEED: f32 = 4.0;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Face {
    Open,
    Blink,
    Happy,
    Ouch,
}

#[derive(Default, Clone, Copy)]
pub struct Input {
    /// Movement in world x/z (length up to 1).
    pub mx: f32,
    pub mz: f32,
    pub jump: bool,
    pub jump_held: bool,
    pub dash: bool,
}

#[derive(Default)]
pub struct Events {
    pub jumped: bool,
    pub landed: bool,
    pub dashed: bool,
    pub bounced: bool,
    pub boosted: bool,
    pub hovering: bool,
    /// Hit a wall hard (speed lost).
    pub bumped: f32,
}

pub struct Pip {
    pub pos: Vec3,
    pub vel: Vec3,
    /// Which way the face looks.
    pub facing: f32,
    /// The shell's rotation.
    pub roll: Mat4,
    pub ground: Option<usize>,
    air: f32,
    jump_buffer: f32,
    pub hover: f32,
    hover_used: f32,
    pub dash: f32,
    dash_cool: f32,
    air_dash_used: bool,
    pub health: u32,
    pub invuln: f32,
    pub face: Face,
    face_timer: f32,
    blink: f32,
    pub t: f32,
    land_squash: f32,
    pub cheer: f32,
    pub visible: bool,
    /// The speed limit right now (eases between areas).
    pub limit: f32,
    /// The golden finish (a secret on the title screen).
    pub gold: bool,
}

impl Pip {
    pub fn new(pos: Vec3, facing: f32) -> Pip {
        Pip {
            pos,
            vel: Vec3::ZERO,
            facing,
            roll: Mat4::IDENTITY,
            ground: None,
            air: 0.0,
            jump_buffer: 0.0,
            hover: 0.0,
            hover_used: 0.0,
            dash: 0.0,
            dash_cool: 0.0,
            air_dash_used: false,
            health: 3,
            invuln: 0.0,
            face: Face::Open,
            face_timer: 0.0,
            blink: 2.0,
            t: 0.0,
            land_squash: 0.0,
            cheer: 0.0,
            visible: true,
            limit: 9.0,
            gold: false,
        }
    }

    pub fn set_face(&mut self, f: Face, secs: f32) {
        self.face = f;
        self.face_timer = secs;
    }

    pub fn speed(&self) -> f32 {
        (self.vel.x * self.vel.x + self.vel.z * self.vel.z).sqrt()
    }

    /// Fast enough to bowl a bug over.
    pub fn charging(&self) -> bool {
        self.dash > 0.0 || self.speed() > 8.5
    }

    pub fn step(&mut self, level: &mut Level, inp: Input, max_speed: f32, dt: f32) -> Events {
        let mut ev = Events::default();
        self.t += dt;
        self.invuln = (self.invuln - dt).max(0.0);
        self.cheer = (self.cheer - dt).max(0.0);
        self.land_squash = (self.land_squash - dt * 5.0).max(0.0);
        self.dash_cool = (self.dash_cool - dt).max(0.0);
        self.limit += (max_speed - self.limit) * (dt * 3.0).min(1.0);
        self.update_face(dt);

        // ride whatever we're on
        let mut normal = Vec3::UP;
        if let Some(g) = self.ground {
            let s = &level.solids[g];
            if s.active {
                self.pos = s.carry(self.pos);
                self.facing += s.yaw - s.prev_yaw;
                normal = s.normal();
            }
        }
        let grounded = self.ground.is_some();

        // rolling: push towards the stick, brake against the motion
        let want = vec3(inp.mx, 0.0, inp.mz);
        let wl = want.length().min(1.0);
        let mut hv = vec3(self.vel.x, 0.0, self.vel.z);
        let sp = hv.length();
        let acc = if grounded { ACCEL } else { AIR_ACCEL };
        if wl > 0.05 {
            let dir = want.normalize();
            let along = if sp > 0.01 { hv.dot(dir) / sp } else { 1.0 };
            // turning hard or reversing brakes first
            if along < 0.2 && sp > 1.0 && grounded {
                let k = (BRAKE * dt / sp).min(1.0);
                hv = hv * (1.0 - k);
            }
            // only push while under the speed limit in that direction
            if hv.dot(dir) < self.limit * wl {
                hv = hv + dir * (acc * wl * dt);
            }
            // steer: bend the velocity towards the stick
            if grounded && sp > 2.0 {
                let target = dir * hv.length();
                hv = hv + (target - hv) * (dt * 2.5 * wl).min(1.0);
            }
        } else if grounded && sp > 0.0 {
            let drag = if normal.y > 0.995 && self.dash <= 0.0 { ROLL_DRAG + GRIP } else { ROLL_DRAG };
            let k = (drag * dt / sp.max(0.5)).min(1.0);
            hv = hv * (1.0 - k);
        }
        // over the area's limit on the flat (reading areas, mostly): ease down
        let sp = hv.length();
        if grounded && sp > self.limit && normal.y > 0.995 && self.dash <= 0.0 {
            let excess = sp - self.limit;
            hv = hv * ((sp - excess * (dt * 4.0).min(1.0)) / sp);
        }
        // slopes pull the marble downhill
        if grounded && normal.y < 0.999 {
            hv = hv + vec3(normal.x, 0.0, normal.z) * (GRAVITY * SLOPE_PULL * dt);
        }
        let sp = hv.length();
        if sp > TERMINAL {
            hv = hv * (TERMINAL / sp);
        }
        self.vel.x = hv.x;
        self.vel.z = hv.z;
        // the face turns to where we're going (or where the stick points)
        let look = if hv.length() > 1.0 { Some(hv) } else if wl > 0.3 { Some(want) } else { None };
        if let Some(l) = look {
            let target = l.x.atan2(l.z);
            let mut d = target - self.facing;
            while d > std::f32::consts::PI {
                d -= std::f32::consts::TAU;
            }
            while d < -std::f32::consts::PI {
                d += std::f32::consts::TAU;
            }
            self.facing += d * (dt * 10.0).min(1.0);
        }

        // jumping with a short buffer and coyote time
        self.jump_buffer = if inp.jump { 0.12 } else { (self.jump_buffer - dt).max(0.0) };
        if grounded {
            self.air = 0.0;
            self.hover_used = 0.0;
            self.air_dash_used = false;
        } else {
            self.air += dt;
        }
        if self.jump_buffer > 0.0 && self.air < 0.1 && self.vel.y <= 1.0 {
            self.vel.y = JUMP + self.vel.y.max(0.0);
            self.ground = None;
            self.air = 0.2;
            self.jump_buffer = 0.0;
            ev.jumped = true;
        }
        // hover: hold jump while falling
        self.hover = 0.0;
        if self.ground.is_none() && inp.jump_held && self.vel.y < 0.0 && self.hover_used < HOVER_TIME && !ev.jumped {
            self.hover_used += dt;
            self.vel.y = self.vel.y.max(-1.2) * 0.9;
            self.hover = 1.0;
            ev.hovering = true;
        }
        // dash
        if inp.dash && self.dash_cool <= 0.0 && (self.ground.is_some() || !self.air_dash_used) {
            let dir = if wl > 0.2 { want.normalize() } else { vec3(self.facing.sin(), 0.0, self.facing.cos()) };
            let cur = vec3(self.vel.x, 0.0, self.vel.z).dot(dir).max(0.0);
            let v = dir * cur.max(DASH_SPEED);
            self.vel.x = v.x;
            self.vel.z = v.z;
            if self.ground.is_none() {
                self.air_dash_used = true;
                self.vel.y = self.vel.y.max(2.5);
            }
            self.dash = DASH_TIME;
            self.dash_cool = 0.6;
            ev.dashed = true;
        }
        self.dash = (self.dash - dt).max(0.0);

        // on a slope the vertical speed follows the surface, so the marble
        // leaves a rising ramp with lift
        if grounded && !ev.jumped && normal.y < 0.999 {
            self.vel.y = -(normal.x * self.vel.x + normal.z * self.vel.z) / normal.y;
        }
        if self.hover == 0.0 {
            self.vel.y -= GRAVITY * dt;
        }
        self.vel.y = self.vel.y.max(-30.0);
        let prev_y = self.pos.y;
        let before = vec3(self.vel.x, 0.0, self.vel.z);
        self.pos = self.pos + self.vel * dt;
        let mut vy = self.vel.y;
        let c = world::collide(level, &mut self.pos, &mut vy, RADIUS, HEIGHT, prev_y);
        self.vel.y = vy;
        let mut ground = c.ground;
        // stay stuck to the ground over small dips and down slopes
        if ground.is_none() && grounded && !ev.jumped && self.vel.y <= 0.5 {
            if let Some((i, top)) = level.ground(self.pos, self.pos.y + 0.05) {
                if self.pos.y - top < 0.35 {
                    self.pos.y = top;
                    self.vel.y = 0.0;
                    ground = Some(i);
                }
            }
        }
        // walls: take the speed the wall stopped (the push moved us back)
        if c.wall {
            let moved = vec3(self.pos.x - (self.pos.x - self.vel.x * dt), 0.0, 0.0);
            let _ = moved;
        }
        let was_grounded = grounded;
        self.ground = ground;
        if let Some(g) = self.ground {
            let s = &mut level.solids[g];
            match s.kind {
                Kind::Bounce(v) => {
                    self.vel.y = v;
                    self.ground = None;
                    self.air = 0.2;
                    self.hover_used = 0.0;
                    s.squash = 1.0;
                    ev.bounced = true;
                }
                Kind::Boost(v) => {
                    let f = s.forward();
                    let along = self.vel.x * f.x + self.vel.z * f.z;
                    if along < v {
                        self.vel.x = f.x * v;
                        self.vel.z = f.z * v;
                        ev.boosted = true;
                    }
                }
                Kind::Paint(i) => {
                    if let Some(p) = level.paint.get_mut(i as usize) {
                        *p = true;
                    }
                }
                _ => {}
            }
            if !was_grounded && self.air > 0.15 && self.ground.is_some() {
                ev.landed = true;
                // landing with the stick let go sticks the landing a bit
                if wl < 0.05 && self.dash <= 0.0 {
                    self.vel.x *= 0.6;
                    self.vel.z *= 0.6;
                }
                self.land_squash = (-prev_y + self.pos.y).abs().min(1.0).max(0.6);
            }
        }
        if c.wall {
            let after = vec3(self.vel.x, 0.0, self.vel.z);
            let lost = before.length() - after.length();
            ev.bumped = lost.max(0.0);
        }

        // roll the shell by the distance travelled on the ground (in the air
        // it keeps spinning as it was)
        let hv = vec3(self.vel.x, 0.0, self.vel.z);
        let d = hv.length() * dt;
        if d > 1e-5 {
            let axis = Vec3::UP.cross(hv).normalize();
            self.roll = rotate_axis(axis, d / RADIUS) * self.roll;
            orthonormalize(&mut self.roll);
        }
        ev
    }

    fn update_face(&mut self, dt: f32) {
        if self.face_timer > 0.0 {
            self.face_timer -= dt;
            if self.face_timer <= 0.0 {
                self.face = Face::Open;
            }
        } else {
            self.blink -= dt;
            if self.blink < 0.12 {
                self.face = Face::Blink;
            }
            if self.blink <= 0.0 {
                self.face = Face::Open;
                self.blink = 2.0 + (self.t * 7.3).sin().abs() * 2.5;
            }
        }
    }

    pub fn hurt(&mut self, from: Vec3) -> bool {
        if self.invuln > 0.0 {
            return false;
        }
        self.health = self.health.saturating_sub(1);
        self.invuln = 1.6;
        let d = vec3(self.pos.x - from.x, 0.0, self.pos.z - from.z).normalize();
        self.vel = d * 7.0 + vec3(0.0, 7.0, 0.0);
        self.ground = None;
        self.set_face(Face::Ouch, 0.9);
        true
    }

    pub fn respawn(&mut self, p: Vec3, facing: f32) {
        self.pos = p;
        self.vel = Vec3::ZERO;
        self.facing = facing;
        self.ground = None;
        self.health = 3;
        self.invuln = 1.0;
        self.dash = 0.0;
    }
}

/// Rotation about a unit axis (Rodrigues).
pub fn rotate_axis(a: Vec3, angle: f32) -> Mat4 {
    let (s, c) = angle.sin_cos();
    let t = 1.0 - c;
    Mat4([
        [t * a.x * a.x + c, t * a.x * a.y - s * a.z, t * a.x * a.z + s * a.y, 0.0],
        [t * a.x * a.y + s * a.z, t * a.y * a.y + c, t * a.y * a.z - s * a.x, 0.0],
        [t * a.x * a.z - s * a.y, t * a.y * a.z + s * a.x, t * a.z * a.z + c, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ])
}

fn orthonormalize(m: &mut Mat4) {
    let r = &mut m.0;
    let x = vec3(r[0][0], r[1][0], r[2][0]).normalize();
    let mut y = vec3(r[0][1], r[1][1], r[2][1]);
    y = (y - x * x.dot(y)).normalize();
    let z = x.cross(y);
    for (k, v) in [x, y, z].iter().enumerate() {
        r[0][k] = v.x;
        r[1][k] = v.y;
        r[2][k] = v.z;
    }
}

/// The model's parts, built once.
pub struct Model {
    pub shell: Mesh,
    pub shell_gold: Mesh,
    pub visor: [Mesh; 4],
    pub band: Mesh,
}

impl Model {
    pub fn new() -> Model {
        let shell = mesh::sphere(Vec3::ZERO, RADIUS, 20, 14, rgba(0.62, 0.78, 0.85, 1.0));
        let visor = [0, 1, 2, 3].map(|k| {
            let u = k as f32 * 0.25;
            mesh::visor(Vec3::ZERO, RADIUS + 0.012, 0.85, 0.48, [u + 0.01, 0.06, u + 0.24, 0.94], rgba(1.0, 1.0, 1.0, 1.0))
        });
        // a glowing band around the middle that stays level (it's on the
        // inner core, like the face)
        let mut band = Mesh::default();
        let segs = 32;
        for k in 0..segs {
            let a0 = k as f32 / segs as f32 * std::f32::consts::TAU;
            let a1 = (k + 1) as f32 / segs as f32 * std::f32::consts::TAU;
            // skip the front where the face is
            let mid = (a0 + a1) * 0.5;
            if mid.cos() > 0.45 {
                continue;
            }
            let r = RADIUS + 0.008;
            let p = |a: f32, y: f32| vec3(a.sin() * r, y, a.cos() * r);
            band.quad([p(a0, -0.035), p(a1, -0.035), p(a1, 0.035), p(a0, 0.035)], [[0.5, 0.5]; 4], rgba(0.3, 0.9, 1.0, 1.0));
        }
        let shell_gold = mesh::sphere(Vec3::ZERO, RADIUS, 20, 14, rgba(1.0, 0.72, 0.25, 1.0));
        Model { shell, shell_gold, visor, band }
    }
}

pub struct Pose {
    pub shell: Mat4,
    pub core: Mat4,
    /// Where the jets fire from when hovering.
    pub jets: [Vec3; 2],
    pub centre: Vec3,
}

pub fn pose(p: &Pip) -> Pose {
    let squash = p.land_squash * 0.15;
    let hop = if p.cheer > 0.0 { (p.cheer * 10.0).sin().abs() * 0.35 } else { 0.0 };
    let centre = p.pos + vec3(0.0, RADIUS * (1.0 - squash) + hop, 0.0);
    let sq = Mat4::scale(vec3(1.0 + squash * 0.6, 1.0 - squash, 1.0 + squash * 0.6));
    let shell = Mat4::translate(centre) * sq * p.roll;
    // the face bobs slightly and leans into the motion
    let lean = (p.speed() / 20.0).min(0.25);
    let wobble = (p.t * 2.0).sin() * 0.03;
    let core = Mat4::translate(centre) * sq * Mat4::rotate_y(p.facing) * Mat4::rotate_x(-lean * 0.4 + wobble);
    let jets = [-0.22f32, 0.22].map(|x| core.transform(vec3(x, -0.45, -0.1)));
    Pose { shell, core, jets, centre }
}

pub fn draw(g: &mut Gfx, m: &Model, pose: &Pose, p: &Pip, tex: &crate::game::Tex) {
    if !p.visible {
        return;
    }
    if p.invuln > 0.0 && ((p.invuln * 20.0) as i32) % 2 == 0 {
        return;
    }
    // the shell: chrome over panel seams (which show it rolling)
    g.pass(Pass::Chrome);
    g.tex(0, &tex.panel, false);
    g.tex(1, &tex.env, true);
    g.reflect(0.55);
    g.model(&pose.shell);
    g.mesh(if p.gold { &m.shell_gold } else { &m.shell });
    // the face and band glow
    g.pass(Pass::Unlit);
    g.tex(0, &tex.face, true);
    let k = match p.face {
        Face::Open => 0,
        Face::Blink => 1,
        Face::Happy => 2,
        Face::Ouch => 3,
    };
    g.model(&pose.core);
    g.mesh(&m.visor[k]);
    g.tex(0, &tex.glow, true);
    g.mesh(&m.band);
}
