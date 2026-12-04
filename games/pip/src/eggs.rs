//! Easter eggs and silly things. Spoilers!
//!
//! - Title screen: L1 R1 L1 R1 UP DOWN IV turns Pip gold.
//! - IV pulls a face (cycles Pip's expressions).
//! - Leave Pip alone for a while and he nods off.
//! - Roll five laps round the charging dock without stopping: it spins up.
//! - The ball pit hides one golden marble: push it out for a reward.
//! - A Lumen Prix racer is parked by the east wall. Don't touch it.
//! - Invisible steps lead west off the heatsink to the developers' ledge.
//! - Bay B modules appear on the Mainboard (HDD platter, network mast).
//! - In the Pad Port the bounce pads press down with the real buttons.
//! - Put a music CD in during the Disc Drive and Pip notices.
//! - December snows on the Mainboard; 14 November is the Tandem's birthday.
//! - Falling off a lot gets remarked upon.
//! - The developers' warp: hold SELECT on the title and press L1/R1.
//! - R3 (F on a keyboard) flips to a bird's-eye camera.

use tandem::math::{vec3, Mat4, Vec3};
use tandem::{buttons, Pad};

use super::{burst, Game, Particle};
use crate::audio::Fx;
use crate::gfx::{rgba, Gfx, Mesh, V};
use crate::mesh;
use crate::player::Face;
use crate::world::{Bit, Zone};

const CODE: [u32; 7] = [buttons::L1, buttons::R1, buttons::L1, buttons::R1, buttons::UP, buttons::DOWN, buttons::IV];
const DOCK_LAPS: f32 = 5.0;
pub const CAR_HOME: Vec3 = Vec3 { x: 35.0, y: 0.0, z: 12.0 };
const PIT: (Vec3, f32) = (Vec3 { x: -26.0, y: 0.0, z: 28.0 }, 5.0);
const BUTTONS: [u32; 4] = [buttons::I, buttons::II, buttons::III, buttons::IV];

/// (month 1-12, day) from Unix time.
pub fn date(unix: i64) -> (u32, u32) {
    let z = unix.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (m, d)
}

pub fn snowing() -> bool {
    date(tandem::time()).0 == 12
}

fn birthday() -> bool {
    date(tandem::time()) == (11, 14)
}

/// A low-slung anti-gravity racer, in Lumen Prix's colours.
pub fn car_mesh() -> Mesh {
    let mut m = mesh::ellipsoid(vec3(0.0, 0.0, 0.0), vec3(0.75, 0.28, 1.9), 16, 8, rgba(0.95, 0.35, 0.3, 1.0));
    m.add(&mesh::ellipsoid(vec3(0.0, 0.18, -0.2), vec3(0.38, 0.2, 0.7), 12, 6, rgba(0.2, 0.25, 0.35, 1.0)));
    for side in [-1.0f32, 1.0] {
        m.add(&mesh::cuboid(vec3(side * 1.0, 0.05, 0.9), 0.35, 0.7, 0.12, rgba(0.9, 0.9, 0.95, 1.0), mesh::TILE));
        m.add(&mesh::cuboid(vec3(side * 0.45, 0.5, 1.6), 0.05, 0.3, 0.35, rgba(0.95, 0.35, 0.3, 1.0), mesh::TILE));
    }
    m
}

impl Game {
    /// Every time an area starts.
    pub(super) fn on_arrive(&mut self) {
        let e = &mut self.eggs;
        e.dock_spin = 0.0;
        e.dock_prev = None;
        e.dock_done = false;
        e.car_gone = None;
        e.golden_home = false;
        e.idle = 0.0;
        let a = &mut self.area;
        a.pip.gold = e.gold;
        if a.level.zone == Zone::Hub && !e.season_shown {
            if birthday() {
                e.season_shown = true;
                a.banner = Some(("HAPPY BIRTHDAY, TANDEM!".into(), 4.0));
                burst(&mut a.particles, a.pip.pos + vec3(0.0, 2.0, 0.0), 50, [1.0, 0.6, 0.9], 8.0, 4.0);
            } else if snowing() {
                e.season_shown = true;
                a.banner = Some(("IT'S SNOWING ON THE MAINBOARD!".into(), 3.5));
            }
        }
    }

    /// The title screen's secrets.
    pub(super) fn title_code(&mut self, pad: &Pad, prev: &Pad) {
        if pad.held(buttons::SELECT) && (pad.pressed(prev, buttons::R1) || pad.pressed(prev, buttons::L1)) {
            const ORDER: [Zone; 5] = [Zone::Hub, Zone::Clock, Zone::Disc, Zone::Forge, Zone::Pad];
            let i = ORDER.iter().position(|z| Some(*z) == self.eggs.warp).unwrap_or(0);
            let n = if pad.pressed(prev, buttons::R1) { (i + 1) % 5 } else { (i + 4) % 5 };
            self.eggs.warp = Some(ORDER[n]);
            self.audio.play(Fx::Beep);
            self.area.banner = Some((format!("DEV WARP: {}", ORDER[n].name()), 30.0));
            self.eggs.code.clear();
            return;
        }
        for b in [buttons::L1, buttons::R1, buttons::UP, buttons::DOWN, buttons::LEFT, buttons::RIGHT, buttons::II, buttons::III, buttons::IV] {
            if pad.pressed(prev, b) {
                self.eggs.code.push(b);
                if self.eggs.code.len() > CODE.len() {
                    self.eggs.code.remove(0);
                }
                if self.eggs.code == CODE {
                    self.eggs.code.clear();
                    self.eggs.gold = !self.eggs.gold;
                    self.area.pip.gold = self.eggs.gold;
                    self.audio.play(Fx::Fanfare);
                    self.area.banner = Some((if self.eggs.gold { "GOLDEN PIP!" } else { "CHROME PIP" }.into(), 2.5));
                }
            }
        }
    }

    /// Called every frame of play.
    pub(super) fn eggs(&mut self, pad: &Pad, prev: &Pad, dt: f32) {
        let a = &mut self.area;
        let e = &mut self.eggs;
        if pad.pressed(prev, buttons::R3) {
            e.birdseye = !e.birdseye;
            self.audio.play_pitched(Fx::Beep, if e.birdseye { 1.3 } else { 0.9 });
        }
        // IV: pull a face
        if pad.pressed(prev, buttons::IV) && a.level.zone != Zone::Pad {
            let f = match a.pip.face {
                Face::Happy => Face::Ouch,
                Face::Ouch => Face::Blink,
                _ => Face::Happy,
            };
            a.pip.set_face(f, 1.2);
            self.audio.play_pitched(Fx::Beep, if f == Face::Happy { 1.4 } else { 0.8 });
        }
        // nodding off
        let still = pad.lx.abs() < 0.15 && pad.ly.abs() < 0.15 && pad.buttons == 0 && pad.rx.abs() < 0.15 && a.pip.speed() < 0.2;
        e.idle = if still { e.idle + dt } else { 0.0 };
        if e.idle > 20.0 {
            a.pip.set_face(Face::Blink, 0.2);
            let t = e.idle - 20.0;
            if (t / 1.4).fract() < dt / 1.4 {
                let at = a.pip.pos + vec3(0.25, 1.2, 0.0);
                a.particles.push(Particle { pos: at, vel: vec3(0.3, 0.7, 0.0), life: 0.0, max: 2.2, color: [0.6, 0.8, 1.0], size: 0.45, gravity: -0.2 });
            }
            if (e.idle - dt) <= 20.0 {
                a.banner = Some(("Z Z Z".into(), 2.0));
            }
        }
        // the Pad Port's pads press with the real buttons
        if a.level.zone == Zone::Pad {
            for (k, b) in BUTTONS.iter().enumerate() {
                if pad.held(*b) {
                    if let Some(&i) = a.level.face_pads.get(k) {
                        a.level.solids[i].squash = a.level.solids[i].squash.max(0.7);
                        if pad.pressed(prev, *b) {
                            let p = a.level.solids[i].pos + vec3(0.0, 0.3, 0.0);
                            burst(&mut a.particles, p, 5, [0.6, 0.9, 1.0], 2.0, k as f32);
                        }
                    }
                }
            }
        }
        if a.level.zone != Zone::Hub {
            return;
        }
        // laps of the dock
        let p = a.pip.pos;
        let r = (p.x * p.x + p.z * p.z).sqrt();
        if !e.dock_done && r > 3.8 && r < 9.0 && a.pip.speed() > 4.5 && a.pip.ground.is_some() {
            let ang = p.x.atan2(p.z);
            if let Some(prev_ang) = e.dock_prev {
                let mut d = ang - prev_ang;
                if d > std::f32::consts::PI {
                    d -= std::f32::consts::TAU;
                }
                if d < -std::f32::consts::PI {
                    d += std::f32::consts::TAU;
                }
                // going the other way starts again
                if e.dock_spin * d < 0.0 {
                    e.dock_spin = 0.0;
                }
                e.dock_spin += d;
            }
            e.dock_prev = Some(ang);
            if e.dock_spin.abs() >= DOCK_LAPS * std::f32::consts::TAU {
                e.dock_done = true;
                self.audio.play(Fx::Fanfare);
                a.banner = Some(("YOU SPUN UP THE DOCK!".into(), 3.0));
                a.pip.set_face(Face::Happy, 3.0);
                burst(&mut a.particles, vec3(0.0, 1.5, 0.0), 40, [0.4, 1.0, 0.8], 7.0, 9.0);
                for k in 0..16 {
                    let an = k as f32 / 16.0 * std::f32::consts::TAU;
                    a.level.bits.push(Bit { pos: vec3(an.cos() * 6.0, 0.8, an.sin() * 6.0), on: None, taken: false, t: 0.0 });
                }
            }
        } else {
            e.dock_prev = None;
            if a.pip.speed() < 2.0 || r > 10.0 {
                e.dock_spin = 0.0;
            }
        }
        // the golden marble, pushed out of the pit
        if !e.golden_home {
            if let Some(b) = a.balls.iter_mut().find(|b| b.golden) {
                let d = b.pos - PIT.0;
                if (d.x.abs() > PIT.1 + 0.6 || d.z.abs() > PIT.1 + 0.6) && b.ground.is_some() {
                    e.golden_home = true;
                    self.audio.play(Fx::Fanfare);
                    a.banner = Some(("THE GOLDEN MARBLE! +25 BITS".into(), 3.0));
                    burst(&mut a.particles, b.pos, 30, [1.0, 0.8, 0.3], 6.0, 2.0);
                    for k in 0..25 {
                        let an = k as f32 * 0.7;
                        let rr = 1.2 + k as f32 * 0.08;
                        a.level.bits.push(Bit { pos: b.pos + vec3(an.cos() * rr, 0.6 + (k % 3) as f32 * 0.3, an.sin() * rr), on: None, taken: false, t: 0.0 });
                    }
                }
            }
        }
        // the racer
        match e.car_gone {
            None => {
                let d = a.pip.pos - CAR_HOME;
                if d.x * d.x + d.z * d.z < 2.6 * 2.6 {
                    e.car_gone = Some(a.time);
                    self.audio.play_pitched(Fx::Warp, 0.6);
                    a.banner = Some(("LUMEN PRIX: OUT NOW FOR THE INTELLA TANDEM".into(), 3.5));
                    burst(&mut a.particles, CAR_HOME + vec3(0.0, 0.8, 2.0), 20, [1.0, 0.5, 0.3], 5.0, 7.0);
                }
            }
            Some(_) => {}
        }
    }

    /// A fall off the world (for the running count).
    pub(super) fn fell(&mut self) {
        self.eggs.falls += 1;
        let msg = match self.eggs.falls {
            5 => "GRAVITY 5, PIP 0",
            15 => "PIP IS A MARBLE, NOT A BIRD",
            30 => "TIP: HOLD I IN THE AIR TO HOVER",
            50 => "THE FLOOR MISSES YOU TOO",
            _ => return,
        };
        self.area.banner = Some((msg.into(), 2.5));
    }
}

/// Where the parked racer is now (None once it's gone over the horizon).
pub fn car_pos(time: f32, gone: Option<f32>) -> Option<(Vec3, f32)> {
    let hover = (time * 2.0).sin() * 0.06;
    match gone {
        None => Some((CAR_HOME + vec3(0.0, 0.75 + hover, 0.0), 0.0)),
        Some(t0) => {
            let t = time - t0;
            let d = t * t * 22.0;
            (d < 160.0).then(|| (CAR_HOME + vec3(0.0, 0.75 + t * 0.3, -d), (t * 4.0).min(0.4)))
        }
    }
}

pub fn draw_car(g: &mut Gfx, mesh: &Mesh, time: f32, gone: Option<f32>) {
    if let Some((p, tilt)) = car_pos(time, gone) {
        g.model(&(Mat4::translate(p) * Mat4::rotate_x(-tilt * 0.3)));
        g.mesh(mesh);
    }
}

/// Snowflakes falling round the camera (additive sprites).
pub fn snow(out: &mut Vec<V>, cam: Vec3, time: f32, right: Vec3, up: Vec3) {
    for k in 0..220 {
        let h = |n: u32| ((k * 7919 + n * 104_729) % 1000) as f32 / 1000.0;
        let x = (h(1) - 0.5) * 60.0;
        let z = (h(2) - 0.5) * 60.0;
        let fall = 1.2 + h(3) * 1.0;
        let y = 16.0 - (time * fall + h(4) * 16.0) % 16.0;
        let wob = (time * (0.8 + h(5)) + k as f32).sin() * 0.4;
        // wrap round the camera so there's always snow nearby
        let wrapx = cam.x + ((x - cam.x).rem_euclid(60.0) - 30.0);
        let wrapz = cam.z + ((z - cam.z).rem_euclid(60.0) - 30.0);
        let p = vec3(wrapx + wob, y - 1.0, wrapz);
        super::sprite(out, p, 0.22 + h(6) * 0.12, rgba(0.6, 0.65, 0.7, 1.0), right, up);
    }
}
