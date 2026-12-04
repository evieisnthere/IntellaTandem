//! The controller LCD: Pip's face and stats, the Mainboard map, and in the
//! Pad Port the radar that shows the invisible path.

use tandem::lcd::{Lcd, LIGHT, MID, ON, W};
use tandem::math::Vec3;

use crate::player::Face;
use crate::world::{Kind, Level, Shape, Zone};

pub enum View<'a> {
    Title,
    Paused,
    Play { face: Face, bits: u32, health: u32, capsules: u32, timer: Option<f32>, level: &'a Level, pip: Vec3, cam_yaw: f32, cores: u8 },
    Cheer,
    Message(&'a str),
}

pub struct PadScreen {
    lcd: Lcd,
    frame: u32,
}

impl PadScreen {
    pub fn new() -> PadScreen {
        PadScreen { lcd: Lcd::new(), frame: 0 }
    }

    pub fn update(&mut self, view: View) {
        self.frame += 1;
        if self.frame % 2 != 0 {
            return;
        }
        let blink = self.frame % 30 < 20;
        let l = &mut self.lcd;
        l.clear(0);
        match view {
            View::Title => {
                face(l, 48, 22, Face::Open, 2);
                l.text_center("PIP", W / 2, 40, 2, ON);
                if blink {
                    l.text_center("PRESS START", W / 2, 56, 1, MID);
                }
            }
            View::Paused => {
                face(l, 48, 22, Face::Blink, 2);
                l.text_center("PAUSED", W / 2, 44, 2, ON);
            }
            View::Message(m) => {
                face(l, 48, 22, Face::Blink, 2);
                if blink {
                    l.text_center(m, W / 2, 50, 1, ON);
                }
            }
            View::Cheer => {
                face(l, 48, 24, Face::Happy, 3);
                if blink {
                    l.text_center("CORE GET!", W / 2, 52, 1, ON);
                }
            }
            View::Play { face: f, bits, health, capsules, timer, level, pip, cam_yaw, cores } => {
                if level.zone == Zone::Pad {
                    radar(l, level, pip, cam_yaw, self.frame);
                    l.text(&format!("{}", bits), 2, 2, 1, ON);
                    return_present(l);
                    return;
                }
                if level.zone == Zone::Hub {
                    map(l, level, pip, cores, blink);
                    return_present(l);
                    return;
                }
                face(l, 24, 24, f, 2);
                // battery cells
                for k in 0..3 {
                    let x = 6 + k * 12;
                    l.frame(x, 50, 10, 10, MID);
                    if (k as u32) < health {
                        l.rect(x + 2, 52, 6, 6, ON);
                    }
                }
                l.text(&format!("{}", bits), 52, 6, 2, ON);
                l.text("BITS", 52, 24, 1, MID);
                match timer {
                    Some(t) => {
                        l.text(&format!("{}:{:04.1}", (t / 60.0) as u32, t % 60.0), 50, 40, 1, ON);
                        l.text("RUN", 50, 50, 1, MID);
                    }
                    None => {
                        for k in 0..2 {
                            let x = 54 + k * 14;
                            l.frame(x, 44, 10, 12, LIGHT);
                            if capsules & (1 << k) != 0 {
                                l.rect(x + 2, 46, 6, 8, ON);
                            }
                        }
                    }
                }
            }
        }
        l.present();
    }
}

fn return_present(l: &mut Lcd) {
    l.present();
}

/// Pip's eyes, centred at (cx, cy), `s` pixels per unit.
fn face(l: &mut Lcd, cx: i32, cy: i32, f: Face, s: i32) {
    l.frame(cx - 14 * s, cy - 9 * s, 28 * s, 18 * s, LIGHT);
    for side in [-1, 1] {
        let ex = cx + side * 6 * s;
        match f {
            Face::Open => {
                l.rect(ex - 2 * s, cy - 4 * s, 4 * s, 8 * s, ON);
                l.rect(ex - 2 * s, cy - 4 * s, s, s, 0);
            }
            Face::Blink => l.rect(ex - 3 * s, cy, 6 * s, s, ON),
            Face::Happy => {
                for d in 0..3 {
                    l.rect(ex - 3 * s + d * s, cy + s - d * s, s, s, ON);
                    l.rect(ex + d * s, cy - s + d * s, s, s, ON);
                }
            }
            Face::Ouch => {
                for d in -2..=2 {
                    l.rect(ex + d * s, cy + d * s, s, s, ON);
                    l.rect(ex + d * s, cy - d * s, s, s, ON);
                }
            }
        }
    }
}

/// The Mainboard from above: the chips, the dock, Pip.
fn map(l: &mut Lcd, level: &Level, pip: Vec3, cores: u8, blink: bool) {
    let s = 64.0 / 84.0;
    let ox = 16.0;
    let to = |x: f32, z: f32| ((ox + (x + 42.0) * s) as i32, ((z + 42.0) * s) as i32);
    l.frame(ox as i32, 0, 64, 64, LIGHT);
    for g in &level.gates {
        let c = g.pos.normalize() * 27.0;
        let (x, y) = to(c.x - 6.5, c.z - 6.5);
        let done = cores & (1 << g.zone.index()) != 0;
        l.frame(x, y, 10, 10, MID);
        if done {
            l.rect(x + 2, y + 2, 6, 6, ON);
        }
    }
    let (x, y) = to(0.0, 0.0);
    l.frame(x - 3, y - 3, 7, 7, MID);
    let (x, y) = to(pip.x, pip.z);
    if blink {
        l.rect(x - 1, y - 1, 3, 3, ON);
    } else {
        l.pixel(x, y, ON);
    }
    l.text(&format!("{}/4", cores.count_ones()), 0, 2, 1, ON);
}

/// The Pad Port's radar: everything near Pip from above, turned so the
/// camera's forward is up. Ghost platforms show bright.
fn radar(l: &mut Lcd, level: &Level, pip: Vec3, cam_yaw: f32, frame: u32) {
    let scale = 3.2;
    let (s, c) = cam_yaw.sin_cos();
    let to = |x: f32, z: f32| {
        let (dx, dz) = (x - pip.x, z - pip.z);
        // camera forward is (-sin, -cos): rotate so it points up the screen
        let rx = dx * c - dz * s;
        let rz = dx * s + dz * c;
        ((48.0 + rx * scale) as i32, (40.0 + rz * scale) as i32)
    };
    for sol in &level.solids {
        if !sol.active {
            continue;
        }
        let ghost = sol.kind == Kind::Ghost;
        let shade = if ghost { ON } else { LIGHT };
        if (sol.pos.y - pip.y).abs() > 4.0 && !ghost {
            continue;
        }
        match sol.shape {
            Shape::Box { hx, hz, .. } | Shape::Ramp { hx, hz, .. } => {
                // the corners, rotated by the solid's yaw, outlined
                let (ys, yc) = sol.yaw.sin_cos();
                let corner = |lx: f32, lz: f32| to(sol.pos.x + lx * yc + lz * ys, sol.pos.z - lx * ys + lz * yc);
                let pts = [corner(-hx, -hz), corner(hx, -hz), corner(hx, hz), corner(-hx, hz)];
                for k in 0..4 {
                    line(l, pts[k], pts[(k + 1) % 4], shade);
                }
                if ghost {
                    let (cx, cy) = to(sol.pos.x, sol.pos.z);
                    l.rect(cx - 1, cy - 1, 3, 3, MID);
                }
            }
            Shape::Cyl { r, .. } => {
                let n = 12;
                for k in 0..n {
                    let a0 = k as f32 / n as f32 * std::f32::consts::TAU;
                    let a1 = (k + 1) as f32 / n as f32 * std::f32::consts::TAU;
                    line(l, to(sol.pos.x + a0.cos() * r, sol.pos.z + a0.sin() * r), to(sol.pos.x + a1.cos() * r, sol.pos.z + a1.sin() * r), shade);
                }
            }
        }
    }
    for b in &level.bits {
        if !b.taken {
            let (x, y) = to(b.pos.x, b.pos.z);
            l.pixel(x, y, MID);
        }
    }
    // Pip
    if frame % 20 < 14 {
        l.rect(46, 38, 5, 5, ON);
    } else {
        l.frame(46, 38, 5, 5, ON);
    }
}

fn line(l: &mut Lcd, a: (i32, i32), b: (i32, i32), shade: u8) {
    let (mut x, mut y) = a;
    let (dx, dy) = ((b.0 - x).abs(), -(b.1 - y).abs());
    let (sx, sy) = (if x < b.0 { 1 } else { -1 }, if y < b.1 { 1 } else { -1 });
    let mut err = dx + dy;
    for _ in 0..400 {
        l.pixel(x, y, shade);
        if (x, y) == b {
            break;
        }
        let e2 = 2 * err;
        if e2 >= dy {
            err += dy;
            x += sx;
        }
        if e2 <= dx {
            err += dx;
            y += sy;
        }
    }
}
