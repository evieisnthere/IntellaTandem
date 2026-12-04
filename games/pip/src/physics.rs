//! Loose marbles: rigid spheres with momentum that roll on the level's
//! solids and slopes, ride moving platforms, and knock into each other and
//! into Pip (elastic impulses with restitution, positional correction,
//! rolling friction). Resting marbles sleep until something touches them.

use tandem::math::{vec3, Mat4, Vec3};

use crate::player::{rotate_axis, Pip, RADIUS as PIP_R};
use crate::world::{self, Level};

/// The marbles' colours (each has its own mesh).
pub const COLORS: [[f32; 3]; 7] = [[1.0, 0.35, 0.4], [1.0, 0.75, 0.25], [0.35, 0.85, 0.5], [0.35, 0.65, 1.0], [0.75, 0.45, 1.0], [0.95, 0.95, 0.95], [1.0, 0.5, 0.8]];

const GRAVITY: f32 = 30.0;
const ROLL_DRAG: f32 = 0.9;
const RESTITUTION: f32 = 0.55;
const PIP_MASS: f32 = 4.0;

#[derive(Clone)]
pub struct Ball {
    /// Centre.
    pub pos: Vec3,
    pub vel: Vec3,
    pub r: f32,
    pub mass: f32,
    pub color: [f32; 3],
    pub roll: Mat4,
    pub ground: Option<usize>,
    pub home: Vec3,
    sleep: f32,
    /// A pin: counts as knocked over once moved away from home.
    pub pin: bool,
    /// The one golden marble hidden in the ball pit.
    pub golden: bool,
}

impl Ball {
    pub fn new(pos: Vec3, r: f32, color: [f32; 3]) -> Ball {
        Ball { pos, vel: Vec3::ZERO, r, mass: r * r * r * 8.0, color, roll: Mat4::IDENTITY, ground: None, home: pos, sleep: 0.0, pin: false, golden: false }
    }

    pub fn asleep(&self) -> bool {
        self.sleep > 1.0
    }

    pub fn knocked(&self) -> bool {
        let d = self.pos - self.home;
        d.x * d.x + d.z * d.z > 0.4 * 0.4 || self.pos.y < self.home.y - 0.5
    }

    fn wake(&mut self) {
        self.sleep = 0.0;
    }
}

/// What happened, for sounds.
#[derive(Default)]
pub struct Hits {
    /// The hardest impact this step (relative speed), and where.
    pub hardest: f32,
    pub at: Vec3,
}

pub fn step(level: &mut Level, balls: &mut [Ball], pip: &mut Pip, dt: f32) -> Hits {
    let mut hits = Hits::default();
    // integrate each awake ball against the world
    for b in balls.iter_mut() {
        if b.asleep() {
            // a sleeping ball still rides its platform
            if let Some(g) = b.ground {
                let s = &level.solids[g];
                if s.pos != s.prev_pos || s.yaw != s.prev_yaw {
                    b.wake();
                } else {
                    continue;
                }
            } else {
                continue;
            }
        }
        let mut normal = Vec3::UP;
        if let Some(g) = b.ground {
            let s = &level.solids[g];
            if s.active {
                let feet = b.pos - vec3(0.0, b.r, 0.0);
                b.pos = s.carry(feet) + vec3(0.0, b.r, 0.0);
                normal = s.normal();
            }
        }
        let grounded = b.ground.is_some();
        let mut hv = vec3(b.vel.x, 0.0, b.vel.z);
        if grounded {
            if normal.y < 0.999 {
                hv = hv + vec3(normal.x, 0.0, normal.z) * (GRAVITY * 1.3 * dt);
                b.vel.y = -(normal.x * hv.x + normal.z * hv.z) / normal.y;
            }
            let sp = hv.length();
            if sp > 0.0 {
                hv = hv * (1.0 - (ROLL_DRAG * dt / sp.max(0.3)).min(1.0));
            }
        }
        b.vel.x = hv.x;
        b.vel.z = hv.z;
        b.vel.y -= GRAVITY * dt;
        let before = hv;
        let mut feet = b.pos - vec3(0.0, b.r, 0.0);
        let prev_y = feet.y;
        feet = feet + b.vel * dt;
        let mut vy = b.vel.y;
        let fall = -b.vel.y;
        let c = world::collide(level, &mut feet, &mut vy, b.r, b.r * 2.0, prev_y);
        // bounce a little on landing
        b.vel.y = if c.ground.is_some() && !grounded && fall > 4.0 { fall * 0.3 } else { vy };
        let mut ground = if b.vel.y > 0.5 { None } else { c.ground };
        if ground.is_none() && grounded && b.vel.y <= 0.5 {
            if let Some((i, top)) = level.ground(feet, feet.y + 0.05) {
                if feet.y - top < 0.25 {
                    feet.y = top;
                    b.vel.y = 0.0;
                    ground = Some(i);
                }
            }
        }
        b.ground = ground;
        let moved = feet + vec3(0.0, b.r, 0.0);
        // walls reflect the velocity (the push says which way)
        if c.wall {
            let push = vec3(moved.x - (b.pos.x + before.x * dt), 0.0, moved.z - (b.pos.z + before.z * dt));
            let pl = push.length();
            if pl > 1e-5 {
                let n = push * (1.0 / pl);
                let vn = b.vel.x * n.x + b.vel.z * n.z;
                if vn < 0.0 {
                    b.vel.x -= n.x * vn * (1.0 + RESTITUTION);
                    b.vel.z -= n.z * vn * (1.0 + RESTITUTION);
                    if -vn > hits.hardest {
                        hits.hardest = -vn;
                        hits.at = moved;
                    }
                }
            }
        }
        b.pos = moved;
        if b.pos.y < level.kill_y {
            b.pos = b.home;
            b.vel = Vec3::ZERO;
            b.ground = None;
        }
        // roll
        let hv = vec3(b.vel.x, 0.0, b.vel.z);
        let d = hv.length() * dt;
        if d > 1e-5 {
            b.roll = rotate_axis(Vec3::UP.cross(hv).normalize(), d / b.r) * b.roll;
        }
        // sleep when still on the ground
        if b.ground.is_some() && b.vel.length() < 0.08 {
            b.sleep += dt;
            if b.asleep() {
                b.vel = Vec3::ZERO;
            }
        } else {
            b.sleep = 0.0;
        }
    }

    // ball against ball
    let n = balls.len();
    for i in 0..n {
        for j in i + 1..n {
            let (a, b) = {
                let (l, r) = balls.split_at_mut(j);
                (&mut l[i], &mut r[0])
            };
            if a.asleep() && b.asleep() {
                continue;
            }
            if let Some(h) = resolve(a.pos, &mut a.vel, a.mass, b.pos, &mut b.vel, b.mass, a.r + b.r) {
                let (da, db) = h.1;
                a.pos = a.pos + da;
                b.pos = b.pos + db;
                a.wake();
                b.wake();
                if h.0 > hits.hardest {
                    hits.hardest = h.0;
                    hits.at = a.pos;
                }
            }
        }
    }

    // Pip against the balls (he's a heavy marble)
    let pc = pip.pos + vec3(0.0, PIP_R, 0.0);
    let mut pv = pip.vel;
    let mut pshift = Vec3::ZERO;
    for b in balls.iter_mut() {
        if let Some(h) = resolve(pc + pshift, &mut pv, PIP_MASS, b.pos, &mut b.vel, b.mass, PIP_R + b.r) {
            pshift = pshift + h.1 .0;
            b.pos = b.pos + h.1 .1;
            b.wake();
            if h.0 > hits.hardest {
                hits.hardest = h.0;
                hits.at = b.pos;
            }
        }
    }
    // Pip keeps his footing: only take the horizontal part
    pip.vel.x = pv.x;
    pip.vel.z = pv.z;
    pip.pos.x += pshift.x;
    pip.pos.z += pshift.z;
    hits
}

/// An impulse between two spheres; returns (impact speed, position fixes).
#[allow(clippy::too_many_arguments)]
fn resolve(pa: Vec3, va: &mut Vec3, ma: f32, pb: Vec3, vb: &mut Vec3, mb: f32, dist: f32) -> Option<(f32, (Vec3, Vec3))> {
    let d = pb - pa;
    let l2 = d.dot(d);
    if l2 >= dist * dist || l2 < 1e-10 {
        return None;
    }
    let l = l2.sqrt();
    let n = d * (1.0 / l);
    let inv = 1.0 / ma + 1.0 / mb;
    // push apart in proportion to mass
    let pen = dist - l;
    let fa = n * (-pen * (1.0 / ma) / inv);
    let fb = n * (pen * (1.0 / mb) / inv);
    let rel = (*vb - *va).dot(n);
    let mut impact = 0.0;
    if rel < 0.0 {
        let j = -(1.0 + RESTITUTION) * rel / inv;
        *va = *va - n * (j / ma);
        *vb = *vb + n * (j / mb);
        impact = -rel;
    }
    Some((impact, (fa, fb)))
}
