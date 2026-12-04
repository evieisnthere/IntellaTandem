//! The Mainboard hub and the four zones, built from blocks and cylinders.
//!
//! Units are metres, y up. Pip jumps about 2 m (more with the hover), so
//! steps up are at most 1.8 m and gaps at most about 4 m.

use tandem::math::{vec3, Vec3};

use crate::gfx::{light_default, Light};
use crate::physics::{Ball, COLORS};
use crate::world::{Deco, Gate, Hazard, Kind, Level, Mat, Motion, Shape, Zone};

const WHITE: [f32; 3] = [1.0, 1.0, 1.0];
const STEEL: [f32; 3] = [0.75, 0.78, 0.82];
const DARK: [f32; 3] = [0.35, 0.36, 0.4];

/// Paint floor size (tiles per side) and its picture: Pip's face.
pub const PAINT_N: usize = 6;
pub const PICTURE: [&str; PAINT_N] = ["cccccc", "cbbbbc", "bwbbwb", "bwbbwb", "bbbbbb", "cbyybc"];

pub fn paint_color(i: usize) -> [f32; 3] {
    let (x, y) = (i % PAINT_N, i / PAINT_N);
    match PICTURE[y].as_bytes()[x] {
        b'b' => [0.1, 0.18, 0.4],
        b'w' => [0.4, 1.0, 1.0],
        b'y' => [1.0, 0.8, 0.3],
        _ => [1.0, 0.35, 0.55],
    }
}

pub fn build(zone: Zone) -> Level {
    match zone {
        Zone::Hub => hub(),
        Zone::Clock => clock(),
        Zone::Disc => disc(),
        Zone::Forge => forge(),
        Zone::Pad => pad(),
    }
}

/// Where each zone's gate stands in the hub, and the direction it faces.
pub fn gate_pos(z: Zone) -> Vec3 {
    match z {
        Zone::Clock => vec3(0.0, 0.0, -17.0),
        Zone::Disc => vec3(17.0, 0.0, 0.0),
        Zone::Forge => vec3(-17.0, 0.0, 0.0),
        Zone::Pad => vec3(0.0, 0.0, 17.0),
        Zone::Hub => Vec3::ZERO,
    }
}

/// The archive's pedestals, in order of artifact id.
pub fn pedestal(i: usize) -> Vec3 {
    let row = (i / 4) as f32;
    let col = (i % 4) as f32;
    vec3(16.0 + col * 2.6, 1.6, 15.0 + row * 3.4)
}

/// A marble run beside a zone's start: a spring up to a deck, then walled
/// chutes on pillars dropping round a loop, with boost pads in the corners
/// that fling the marble into the next leg. `o` is the spring on the floor;
/// `flip` mirrors the run in z; `yard` adds a floor (and a walkway from the
/// start platform) for zones that float in the void.
fn marble_run(l: &mut Level, o: Vec3, flip: bool, yard: bool, color: [f32; 3]) {
    let fz = if flip { -1.0 } else { 1.0 };
    let at = |x: f32, y: f32, z: f32| o + vec3(x, y, z * fz);
    let wall = [0.3, 0.32, 0.38];
    if yard {
        l.block(at(5.0, 0.0, -8.5), 8.5, 11.0, 3.0, Mat::Pcb, [0.8, 0.9, 0.85]);
        l.block(vec3(o.x - 5.75, o.y - 0.02, o.z), 2.25, 1.5, 3.0, Mat::Metal, STEEL);
        l.trace(vec3(o.x - 8.0, o.y + 0.01, o.z), at(-1.2, 0.01, 0.0), 0.3, color);
    }
    // the spring
    let i = l.cyl(at(0.0, 0.3, 0.0), 1.0, 0.5, Mat::Panel, color);
    l.kind(i, Kind::Bounce(20.0));
    l.lamp(at(0.0, 0.6, 0.0), 2.5, color);
    l.hint(at(-1.8, 0.0, 0.8), 1.2, "MARBLE RUN: TAKE THE SPRING UP AND SET A TIME");
    // the course: from the deck, (direction, length, drop) per leg
    let start = at(0.0, 6.0, -4.0);
    let legs: [(f32, f32, f32, f32); 4] = [(0.0, -1.0, 10.0, 2.0), (1.0, 0.0, 8.0, 1.5), (0.0, 1.0, 12.0, 1.5), (-1.0, 0.0, 4.0, 1.0)];
    let pad = 1.6;
    l.block(start, 2.2, 2.2, start.y - o.y, Mat::Metal, STEEL);
    l.bit_ring(start + vec3(0.0, 0.8, 0.0), 1.2, 5);
    let mut p = start;
    let mut first = true;
    for (k, &(dx, dz, len, drop)) in legs.iter().enumerate() {
        let d = vec3(dx, 0.0, dz * fz);
        let yaw = d.x.atan2(d.z);
        let edge = if first { 2.2 } else { pad };
        first = false;
        let mid = p + d * (edge + len * 0.5) - vec3(0.0, drop * 0.5, 0.0);
        l.chute(mid, yaw, 1.3, len * 0.5, -drop, Mat::Tile, color, wall);
        let a = p + d * edge + vec3(0.0, 0.7, 0.0);
        let b = a + d * len - vec3(0.0, drop, 0.0);
        l.bit_line(a.lerp(b, 0.15), a.lerp(b, 0.85), (len / 2.5) as usize + 1);
        p = p + d * (edge + len + pad) - vec3(0.0, drop, 0.0);
        let last = k + 1 == legs.len();
        let h = (p.y - o.y).max(0.3);
        if last {
            // the finish: a pad on the floor
            l.block(p + vec3(0.0, 0.01, 0.0), pad, pad, 0.3, Mat::Stripes, WHITE);
            l.runs.push((start, p));
            l.lamp(p + vec3(0.0, 0.4, 0.0), 3.0, [1.0, 0.85, 0.4]);
            // loose marbles to scatter at the bottom
            for m in 0..6 {
                let q = p + d * (3.5 + (m / 3) as f32 * 1.1) + vec3(-d.z, 0.0, d.x) * ((m % 3) as f32 - 1.0) * 1.1;
                l.balls.push(Ball::new(q + vec3(0.0, 0.4, 0.0), 0.4, COLORS[(m + k) % COLORS.len()]));
            }
        } else {
            let (nx, nz, _, _) = legs[k + 1];
            let nd = vec3(nx, 0.0, nz * fz);
            let i = l.block(p, pad, pad, h, Mat::Stripes, color);
            l.kind(i, Kind::Boost(14.0));
            l.yaw(i, nd.x.atan2(nd.z));
            // a backstop on the outside of the corner
            let w = p + d * (pad + 0.25) + vec3(0.0, 0.9, 0.0);
            let (hx, hz) = if d.x != 0.0 { (0.25, pad + 0.5) } else { (pad + 0.5, 0.25) };
            l.block(w, hx, hz, 0.9 + h, Mat::Metal, wall);
            l.lamp(p + vec3(0.0, 0.3, 0.0), 2.0, color);
        }
    }
}

/// A pen full of loose marbles to plough through.
fn ball_pit(l: &mut Level, c: Vec3, half: f32, rows: usize) {
    let wall = [0.85, 0.85, 0.9];
    for (dx, dz, hx, hz) in [(0.0, -half, half + 0.25, 0.25), (0.0, half, half + 0.25, 0.25), (-half, 0.0, 0.25, half - 0.25), (half, 0.0, 0.25, half - 0.25)] {
        l.block(c + vec3(dx, 0.7, dz), hx, hz, 0.7, Mat::Panel, wall);
    }
    let step = half * 2.0 / rows as f32;
    for i in 0..rows {
        for j in 0..rows {
            let r = 0.38 + ((i * 7 + j * 3) % 4) as f32 * 0.04;
            let p = c + vec3(-half + step * (i as f32 + 0.5), r, -half + step * (j as f32 + 0.5));
            let mut b = Ball::new(p, r, COLORS[(i * 3 + j * 5) % COLORS.len()]);
            // one golden marble, somewhere in the middle
            b.golden = i == rows / 2 + 1 && j == rows / 2 - 1;
            l.balls.push(b);
        }
    }
}

/// A bowling lane with ten marble pins; Pip is the ball.
fn bowling(l: &mut Level, start: Vec3) {
    let lane_y = start.y + 0.25;
    let len = 24.0;
    let c = start + vec3(len * 0.5, 0.0, 0.0);
    l.block(vec3(c.x, lane_y, c.z), len * 0.5, 2.0, 0.5, Mat::Tile, [0.95, 0.85, 0.65]);
    for side in [-1.0f32, 1.0] {
        l.block(vec3(c.x + 1.0, lane_y + 0.45, c.z + side * 2.25), len * 0.5 - 1.0, 0.25, 0.7, Mat::Metal, DARK);
    }
    l.block(vec3(start.x + len + 0.3, lane_y + 1.0, c.z), 0.3, 2.5, 1.5, Mat::Metal, DARK);
    let i = l.block(vec3(start.x + 1.5, lane_y + 0.01, c.z), 1.2, 1.6, 0.3, Mat::Stripes, [1.0, 0.6, 0.3]);
    l.kind(i, Kind::Boost(16.0));
    l.yaw(i, std::f32::consts::FRAC_PI_2);
    l.hint(vec3(start.x - 2.5, 0.0, c.z), 1.8, "BOWLING: YOU ARE THE BALL. KNOCK ALL TEN DOWN");
    let r = 0.3;
    for row in 0..4 {
        for k in 0..=row {
            let x = start.x + len - 5.0 + row as f32 * 0.62;
            let z = c.z + (k as f32 - row as f32 * 0.5) * 0.72;
            let mut b = Ball::new(vec3(x, lane_y + r, z), r, [0.95, 0.95, 0.95]);
            b.pin = true;
            l.balls.push(b);
        }
    }
    for k in 0..4 {
        l.lamp(vec3(start.x + 4.0 + k as f32 * 5.5, lane_y + 0.1, c.z + 2.6), 1.2, [1.0, 0.7, 0.3]);
        l.lamp(vec3(start.x + 4.0 + k as f32 * 5.5, lane_y + 0.1, c.z - 2.6), 1.2, [1.0, 0.7, 0.3]);
    }
}

/// The world around a zone: the console's own board far below (falling
/// shows it rushing up), glowing traces across it, and huge components
/// standing round the course, fading into the fog.
fn backdrop(l: &mut Level, color: [f32; 3], len: f32) {
    let floor = l.kill_y - 10.0;
    let dark = [0.32, 0.4, 0.36];
    l.deco.push(Deco::Prop { top: vec3(0.0, floor, -len * 0.5), shape: Shape::Box { hx: 200.0, hz: 200.0, h: 1.0 }, mat: Mat::Pcb, color: crate::gfx::rgb3(dark), yaw: 0.0 });
    let mut rng = 0x9E37_79B9u32 ^ (len as u32).wrapping_mul(2654435761) ^ ((color[0] * 255.0) as u32) << 8;
    let mut rand = move || {
        rng ^= rng << 13;
        rng ^= rng >> 17;
        rng ^= rng << 5;
        (rng % 10_000) as f32 / 10_000.0
    };
    // traces: long runs with a right-angle jog
    for k in 0..14 {
        let x = -70.0 + k as f32 * 11.0 + rand() * 4.0;
        let z0 = 40.0 - rand() * 20.0;
        let z1 = -len - 20.0 - rand() * 30.0;
        let jog = z0 + (z1 - z0) * (0.3 + rand() * 0.4);
        let x2 = x + (rand() - 0.5) * 16.0;
        let w = 0.4 + rand() * 0.8;
        let c = [color[0] * 0.55, color[1] * 0.55, color[2] * 0.55];
        let y = floor + 0.05;
        l.trace(vec3(x, y, z0), vec3(x, y, jog), w, c);
        l.trace(vec3(x, y, jog), vec3(x2, y, jog), w, c);
        l.trace(vec3(x2, y, jog), vec3(x2, y, z1), w, c);
    }
    // giant parts either side of the course (well clear of it)
    let mut z = 30.0;
    while z > -len - 40.0 {
        for side in [-1.0f32, 1.0] {
            let x = side * (48.0 + rand() * 40.0);
            let kind = rand();
            if kind < 0.45 {
                // an electrolytic capacitor: a tall can with a stripe
                let r = 4.0 + rand() * 5.0;
                let h = 25.0 + rand() * 35.0;
                let can = if rand() < 0.5 { [0.2, 0.28, 0.6] } else { [0.14, 0.14, 0.18] };
                l.deco.push(Deco::Prop { top: vec3(x, floor + h, z), shape: Shape::Cyl { r, h, segs: 20 }, mat: Mat::Metal, color: crate::gfx::rgb3(can), yaw: 0.0 });
                l.deco.push(Deco::Prop { top: vec3(x, floor + h + 0.3, z), shape: Shape::Cyl { r: r * 0.92, h: 0.3, segs: 20 }, mat: Mat::Metal, color: crate::gfx::rgb3([0.75, 0.78, 0.82]), yaw: 0.0 });
            } else if kind < 0.75 {
                // a chip on the board, pins and all
                let hw = 8.0 + rand() * 8.0;
                let top = floor + 2.0 + rand() * 2.0;
                l.deco.push(Deco::Prop { top: vec3(x, top, z), shape: Shape::Box { hx: hw, hz: hw, h: top - floor }, mat: Mat::Chip((rand() * 4.0) as u8 % 4), color: crate::gfx::rgb3([0.9, 0.9, 0.9]), yaw: 0.0 });
                l.lamp(vec3(x, top + 1.0, z), 6.0, color);
            } else {
                // a heatsink: a block of tall fins
                let fins = 5 + (rand() * 5.0) as usize;
                let h = 12.0 + rand() * 18.0;
                for f in 0..fins {
                    let fx = x + (f as f32 - fins as f32 * 0.5) * 2.2;
                    l.deco.push(Deco::Prop { top: vec3(fx, floor + h, z), shape: Shape::Box { hx: 0.35, hz: 7.0, h }, mat: Mat::Metal, color: crate::gfx::rgb3([0.6, 0.63, 0.68]), yaw: 0.0 });
                }
            }
        }
        z -= 28.0 + rand() * 18.0;
    }
}

fn hub() -> Level {
    let mut l = Level::new(Zone::Hub, Light { fog_start: 45.0, fog_end: 120.0, ..light_default() });
    l.sky = ([0.01, 0.03, 0.05], [0.05, 0.16, 0.16]);
    l.spawn = vec3(0.0, 0.6, 3.5);
    l.cam_yaw = 0.0;
    l.kill_y = -12.0;
    // the board
    l.block(vec3(0.0, 0.0, 0.0), 40.0, 40.0, 3.0, Mat::Pcb, [0.9, 1.0, 0.92]);
    // a rim so nobody falls off the edge of the world
    for (x, z, hx, hz) in [(0.0, -39.5, 40.0, 0.5), (0.0, 39.5, 40.0, 0.5), (-39.5, 0.0, 0.5, 40.0), (39.5, 0.0, 0.5, 40.0)] {
        l.block(vec3(x, 1.5, z), hx, hz, 2.0, Mat::Metal, DARK);
    }
    // the charging dock in the middle, with a socket for each core
    l.cyl(vec3(0.0, 0.35, 0.0), 4.0, 1.0, Mat::Metal, STEEL);
    l.cyl(vec3(0.0, 0.6, 0.0), 2.4, 1.0, Mat::Panel, [0.55, 0.9, 0.85]);
    // the four chips and their gates
    for (k, z) in Zone::ALL.iter().enumerate() {
        let g = gate_pos(*z);
        let dir = g.normalize();
        let c = dir * 27.0;
        l.block(vec3(c.x, 3.2, c.z), 6.5, 6.5, 3.5, Mat::Chip(k as u8), WHITE);
        // pins along the sides
        for side in 0..4 {
            for p in 0..6 {
                let o = -5.0 + p as f32 * 2.0;
                let (px, pz, hx, hz) = match side {
                    0 => (c.x + o, c.z - 7.2, 0.35, 0.8),
                    1 => (c.x + o, c.z + 7.2, 0.35, 0.8),
                    2 => (c.x - 7.2, c.z + o, 0.8, 0.35),
                    _ => (c.x + 7.2, c.z + o, 0.8, 0.35),
                };
                l.block(vec3(px, 0.35, pz), hx, hz, 0.5, Mat::Metal, [0.95, 0.85, 0.6]);
            }
        }
        l.gates.push(Gate { pos: g, zone: *z });
        // the trace from the dock to the gate
        l.trace(dir * 4.2 + vec3(0.0, 0.02, 0.0), g + vec3(0.0, 0.02, 0.0), 0.5, z.color());
        let side = vec3(-dir.z, 0.0, dir.x);
        l.trace(dir * 4.2 + side * 1.0 + vec3(0.0, 0.02, 0.0), g + side * 1.0 + vec3(0.0, 0.02, 0.0), 0.2, z.color());
        l.trace(dir * 4.2 - side * 1.0 + vec3(0.0, 0.02, 0.0), g - side * 1.0 + vec3(0.0, 0.02, 0.0), 0.2, z.color());
        // steps up the chip's side to bits on top
        let s1 = c + side * 9.0;
        l.cyl(vec3(s1.x, 1.2, s1.z), 1.2, 1.5, Mat::Metal, [0.3, 0.4, 0.7]);
        let s2 = c + side * 8.2 - dir * 2.5;
        l.cyl(vec3(s2.x, 2.6, s2.z), 1.0, 3.0, Mat::Metal, [0.3, 0.4, 0.7]);
        l.bit_ring(vec3(c.x, 4.2, c.z), 3.0, 6);
        l.bit_line(dir * 6.0 + vec3(0.0, 0.8, 0.0), g - dir * 2.5 + vec3(0.0, 0.8, 0.0), 4);
    }
    // capacitors: a climb in the north-east corner
    for (k, (x, z, top, r)) in [(13.0, -12.0, 1.0, 1.3), (16.0, -14.5, 2.4, 1.2), (19.0, -12.5, 3.8, 1.2), (21.5, -16.0, 5.2, 1.4)].iter().enumerate() {
        let i = l.cyl(vec3(*x, *top, *z), *r, *top + 0.5, Mat::Metal, if k % 2 == 0 { [0.25, 0.35, 0.8] } else { [0.15, 0.15, 0.2] });
        let _ = i;
        l.bit(vec3(*x, top + 0.9, *z));
    }
    l.bit_ring(vec3(21.5, 6.2, -16.0), 0.8, 4);
    // resistor bank on the west (low stripy blocks to hop along)
    for k in 0..6 {
        let x = -12.0 - k as f32 * 2.4;
        l.block(vec3(x, 0.6 + (k % 2) as f32 * 0.6, -12.0), 0.6, 1.6, 1.4, Mat::Panel, [0.85, 0.7, 0.45]);
        l.bit(vec3(x, 1.8 + (k % 2) as f32 * 0.6, -12.0));
    }
    // the heatsink: tall fins in the south-west
    for k in 0..7 {
        l.block(vec3(-14.0 - k as f32 * 1.3, 2.5, 14.0), 0.25, 3.0, 2.6, Mat::Metal, STEEL);
    }
    l.block(vec3(-17.9, 3.0, 14.0), 4.4, 3.4, 0.5, Mat::Metal, STEEL);
    l.bit_line(vec3(-14.5, 3.8, 14.0), vec3(-21.5, 3.8, 14.0), 5);
    l.block(vec3(-10.8, 1.2, 14.0), 1.0, 1.0, 1.4, Mat::Metal, DARK);
    l.block(vec3(-12.2, 2.0, 16.6), 1.0, 1.0, 1.5, Mat::Metal, DARK);
    // the archive: a raised deck in the south-east with eight pedestals
    l.block(vec3(19.9, 0.8, 16.7), 6.2, 4.2, 1.5, Mat::Panel, [0.6, 0.65, 0.75]);
    l.block(vec3(12.6, 0.4, 16.7), 1.0, 2.0, 1.0, Mat::Panel, [0.6, 0.65, 0.75]);
    for i in 0..8 {
        let p = pedestal(i);
        l.cyl(vec3(p.x, p.y, p.z), 0.55, 0.8, Mat::Metal, STEEL);
        l.deco.push(Deco::Beam { pos: p, h: 2.5, color: [0.4, 0.9, 1.0] });
    }
    l.hint(vec3(12.6, 0.0, 16.7), 4.0, "THE ARCHIVE: CAPSULES YOU FIND ARE KEPT HERE");
    // board LEDs and loose bits
    for (x, z, c) in [(6.0, -6.0, [0.3, 1.0, 0.5]), (-6.0, 6.0, [1.0, 0.4, 0.3]), (8.0, 8.0, [0.4, 0.8, 1.0]), (-8.0, -7.0, [1.0, 0.8, 0.3])] {
        l.block(vec3(x, 0.4, z), 0.5, 0.3, 0.5, Mat::Panel, [0.9, 0.9, 0.95]);
        l.lamp(vec3(x, 0.7, z), 1.6, c);
    }
    l.bit_ring(vec3(0.0, 0.8, 0.0), 6.0, 10);
    l.bug(vec3(-8.0, 0.0, 10.0), vec3(-2.0, 0.0, 12.0), 1.6);
    l.bug(vec3(10.5, 0.0, -22.0), vec3(10.5, 0.0, -14.0), 1.8);
    l.hint(vec3(0.0, 0.0, 3.5), 3.5, "STICK TO MOVE  I TO JUMP  HOLD I TO HOVER");
    l.hint(vec3(0.0, 0.0, -8.0), 3.0, "II TO DASH  Q E OR THE RIGHT STICK TURN THE CAMERA");
    l.slow.push((vec3(19.9, 0.0, 16.7), 7.0));
    // the physics corner: a ball pit, a bowling lane, a marble run
    ball_pit(&mut l, vec3(-26.0, 0.0, 28.0), 5.0, 7);
    l.hint(vec3(-26.0, 0.0, 21.0), 1.8, "THE BALL PIT: EVERY MARBLE IS SIMULATED");
    bowling(&mut l, vec3(11.0, 0.0, -30.0));
    marble_run(&mut l, vec3(-34.0, 0.0, -14.0), false, false, [0.5, 0.95, 0.6]);
    // a secret: invisible steps west off the heatsink to the developers' ledge
    l.hint(vec3(-17.9, 3.0, 14.0), 1.5, "THE HEATSINK HUMS... SOMETHING IS OUT TO THE WEST");
    for (k, (x, y, z)) in [(-24.6, 3.6, 14.0), (-27.2, 4.3, 14.6), (-29.8, 5.0, 15.2)].iter().enumerate() {
        let i = l.block(vec3(*x, *y, *z), 1.1, 1.1, 0.4, Mat::Tile, [0.3, 0.85, 1.0]);
        l.kind(i, Kind::Ghost);
        l.bit(vec3(*x, y + 0.8, *z));
        let _ = k;
    }
    l.block(vec3(-33.6, 5.6, 15.6), 2.3, 2.3, 0.6, Mat::Panel, [0.3, 0.3, 0.36]);
    l.hint(vec3(-33.6, 5.6, 15.6), 2.3, "INTELLA STUDIOS WAS HERE. THANKS FOR LOOKING, HI MUM!");
    l.bit_ring(vec3(-33.6, 6.4, 15.6), 1.4, 12);
    l.deco.push(Deco::Beam { pos: vec3(-33.6, 5.6, 15.6), h: 6.0, color: [1.0, 0.8, 0.4] });
    // Bay B hardware shows up on the Mainboard too
    let bay_b = tandem::bay_b();
    if bay_b == tandem::lumen::bay_b::HDD {
        let i = l.add(vec3(30.0, 0.5, 31.0), Shape::Cyl { r: 3.0, h: 0.5, segs: 40 }, Mat::Disc, WHITE);
        l.moving(i, Motion::Spin { rate: 1.4 });
        l.bit_on(i, vec3(2.0, 0.8, 0.0));
        l.bit_on(i, vec3(-2.0, 0.8, 0.0));
        l.hint(vec3(30.0, 0.5, 26.5), 1.5, "HDD MODULE IN BAY B: ITS PLATTER SPINS AT 7200 RPM (ROUGHLY)");
    }
    if bay_b == tandem::lumen::bay_b::NETWORK || bay_b == tandem::lumen::bay_b::OVERDRIVE {
        l.cyl(vec3(-35.0, 6.0, 35.0), 0.25, 6.0, Mat::Metal, STEEL);
        l.cyl(vec3(-35.0, 0.3, 35.0), 1.2, 0.3, Mat::Metal, DARK);
        l.lamp(vec3(-35.0, 6.4, 35.0), 2.5, [1.0, 0.3, 0.3]);
        l.hint(vec3(-35.0, 0.0, 35.0), 2.2, "NETWORK MODULE DETECTED. HELLO, WORLD!");
    }
    if bay_b == tandem::lumen::bay_b::DVD {
        l.hint(vec3(0.0, 0.0, 9.0), 1.6, "A DVD MODULE! TWO DISCS AT ONCE. PIP IS IMPRESSED");
    }
    l.checkpoints.push(l.spawn);
    l
}

fn clock() -> Level {
    let mut l = Level::new(
        Zone::Clock,
        Light { color: [0.9, 0.7, 0.45], sky: [0.45, 0.38, 0.32], ground: [0.22, 0.15, 0.1], fog: [0.12, 0.07, 0.04], fog_start: 30.0, fog_end: 110.0, ..light_default() },
    );
    l.sky = ([0.03, 0.02, 0.02], [0.22, 0.12, 0.05]);
    l.spawn = vec3(0.0, 0.0, 2.0);
    l.kill_y = -14.0;
    let amber = [1.0, 0.65, 0.25];
    // start
    l.block(vec3(0.0, 0.0, 0.0), 4.0, 4.0, 3.0, Mat::Metal, STEEL);
    l.hint(vec3(0.0, 0.0, 1.0), 3.0, "THE CLOCK CORE KEEPS TIME TO THE MUSIC");
    marble_run(&mut l, vec3(12.0, 0.0, 0.0), false, true, amber);
    // transistor steps
    l.block(vec3(0.0, 0.8, -6.5), 2.0, 1.5, 3.0, Mat::Panel, amber);
    l.block(vec3(2.0, 1.6, -10.5), 1.8, 1.5, 3.0, Mat::Panel, amber);
    l.block(vec3(-1.0, 1.6, -14.5), 2.5, 1.5, 3.0, Mat::Panel, amber);
    l.bit_line(vec3(0.0, 1.6, -6.5), vec3(-1.0, 2.4, -14.5), 4);
    // beat pistons
    l.hint(vec3(-1.0, 1.6, -15.0), 2.5, "THE PISTONS RISE ON THE BEAT");
    for k in 0..5 {
        let z = -19.5 - k as f32 * 4.0;
        let x = if k % 2 == 0 { -1.0 } else { 1.0 };
        let i = l.cyl(vec3(x, -0.5, z), 1.4, 8.0, Mat::Metal, [0.8, 0.6, 0.4]);
        l.moving(i, Motion::Beat { amp: 2.4, every: 2.0, phase: k as f32 });
        l.bit_on(i, vec3(0.0, 0.9, 0.0));
    }
    l.block(vec3(0.0, 1.0, -41.0), 4.0, 3.0, 3.0, Mat::Metal, STEEL);
    l.checkpoints.push(vec3(0.0, 1.0, -41.0));
    // shuttles across the bus
    for k in 0..3 {
        let z = -46.5 - k as f32 * 4.0;
        let i = l.block(vec3(-4.0, 1.0, z), 1.8, 1.6, 0.6, Mat::Stripes, WHITE);
        l.moving(i, Motion::Slide { off: vec3(8.0, 0.0, 0.0), period: 3.6, phase: k as f32 * 0.33 });
        l.bit_on(i, vec3(0.0, 0.8, 0.0));
    }
    // the bus lines underneath
    for k in 0..6 {
        let x = -6.0 + k as f32 * 2.4;
        l.trace(vec3(x, -4.0, -44.0), vec3(x, -4.0, -60.0), 0.4, amber);
    }
    // bug yard
    l.block(vec3(0.0, 1.0, -64.0), 6.0, 5.5, 3.0, Mat::Metal, STEEL);
    l.checkpoints.push(vec3(0.0, 1.0, -60.0));
    l.bug(vec3(-4.0, 1.0, -62.5), vec3(4.0, 1.0, -62.5), 2.2);
    l.bug(vec3(4.0, 1.0, -66.5), vec3(-4.0, 1.0, -66.5), 2.0);
    l.bit_ring(vec3(0.0, 1.8, -64.0), 3.0, 8);
    l.hint(vec3(0.0, 1.0, -59.5), 2.5, "JUMP ON BUGS OR SPIN INTO THEM");
    // a side ledge with the first capsule (up a stair of pistons)
    let i = l.cyl(vec3(-7.6, 1.0, -62.0), 1.0, 4.0, Mat::Metal, [0.8, 0.6, 0.4]);
    l.moving(i, Motion::Beat { amp: 2.0, every: 4.0, phase: 0.0 });
    l.block(vec3(-10.0, 4.6, -65.5), 1.5, 1.5, 5.0, Mat::Panel, amber);
    l.capsules.push((0, vec3(-10.0, 5.4, -65.5), false));
    // gear discs
    for (k, (z, rate)) in [(-74.0, 0.7), (-82.5, -0.9)].iter().enumerate() {
        let i = l.cyl(vec3(0.0, 1.0 + k as f32 * 0.8, *z), 3.6, 0.8, Mat::Metal, [0.85, 0.75, 0.55]);
        l.moving(i, Motion::Spin { rate: *rate });
        for b in 0..5 {
            let a = b as f32 / 5.0 * std::f32::consts::TAU;
            l.bit_on(i, vec3(a.cos() * 2.6, 0.8, a.sin() * 2.6));
        }
    }
    l.block(vec3(0.0, 2.4, -88.5), 3.0, 2.0, 3.0, Mat::Metal, STEEL);
    l.checkpoints.push(vec3(0.0, 2.4, -88.5));
    // the clock tower: a crystal with platforms spiralling up it
    let c = vec3(0.0, 0.0, -97.0);
    l.cyl(vec3(c.x, 17.0, c.z), 2.2, 22.0, Mat::Panel, [1.0, 0.75, 0.4]);
    l.lamp(vec3(c.x, 18.5, c.z), 6.0, amber);
    let mut y = 2.4;
    for k in 0..10 {
        let a = std::f32::consts::FRAC_PI_2 + k as f32 * 0.75;
        y += 1.5;
        let p = vec3(c.x + a.cos() * 4.3, y, c.z + a.sin() * 4.3);
        let i = l.block(p, 1.3, 1.0, 0.6, Mat::Panel, if k % 3 == 2 { [1.0, 0.85, 0.5] } else { amber });
        l.yaw(i, -a);
        if k % 3 == 2 {
            l.moving(i, Motion::Bob { amp: 0.35, period: 2.0, phase: 0.0 });
        }
        l.bit(p + vec3(0.0, 0.8, 0.0));
        if k == 5 {
            // a ledge behind the tower with the second capsule
            let q = vec3(c.x + a.cos() * 9.0, y + 0.6, c.z + a.sin() * 9.0);
            l.block(q, 1.4, 1.4, 0.6, Mat::Panel, amber);
            l.capsules.push((1, q + vec3(0.0, 0.8, 0.0), false));
            l.checkpoints.push(p);
        }
    }
    // the top
    l.cyl(vec3(c.x, y + 1.8, c.z), 3.4, 0.3, Mat::Metal, STEEL);
    l.core = Some(vec3(c.x, y + 3.0, c.z));
    backdrop(&mut l, amber, 110.0);
    l
}

fn disc() -> Level {
    let mut l = Level::new(
        Zone::Disc,
        Light { color: [0.7, 0.65, 0.95], sky: [0.4, 0.38, 0.6], ground: [0.15, 0.1, 0.22], fog: [0.06, 0.04, 0.12], fog_start: 30.0, fog_end: 110.0, ..light_default() },
    );
    l.sky = ([0.02, 0.01, 0.04], [0.14, 0.08, 0.24]);
    l.spawn = vec3(0.0, 0.0, 3.0);
    l.kill_y = -14.0;
    let violet = [0.65, 0.5, 1.0];
    // the tray we start on
    l.block(vec3(0.0, 0.0, 0.0), 4.0, 5.0, 2.0, Mat::Panel, [0.3, 0.3, 0.36]);
    l.hint(vec3(0.0, 0.0, 2.0), 3.0, "THE DISC IS SPINNING: WATCH FOR THE LASER");
    marble_run(&mut l, vec3(12.0, 0.0, 0.0), true, true, violet);
    l.block(vec3(0.0, -0.5, -6.6), 1.6, 1.4, 1.0, Mat::Stripes, WHITE);
    // the disc
    let c = vec3(0.0, -1.0, -26.0);
    let d = l.add(c, Shape::Cyl { r: 18.0, h: 0.6, segs: 48 }, Mat::Disc, WHITE);
    l.moving(d, Motion::Spin { rate: 0.32 });
    l.checkpoints.push(vec3(0.0, -1.0, -10.5));
    for (r, n) in [(9.0, 10), (14.5, 14)] {
        for k in 0..n {
            let a = k as f32 / n as f32 * std::f32::consts::TAU;
            l.bit_on(d, vec3(a.cos() * r, 0.8, a.sin() * r));
        }
    }
    // laser sleds: beams that slide along their rails over the disc
    l.hazards.push(Hazard { a: vec3(-16.5, -1.0, -26.0), b: vec3(-5.0, -1.0, -26.0), period: 5.0, r: 0.45, h: 7.0, pos: Vec3::ZERO });
    l.hazards.push(Hazard { a: vec3(0.0, -1.0, -42.5), b: vec3(0.0, -1.0, -31.0), period: 6.5, r: 0.45, h: 7.0, pos: Vec3::ZERO });
    l.deco.push(Deco::Prop { top: vec3(-10.8, 6.6, -26.0), shape: Shape::Box { hx: 6.5, hz: 0.4, h: 0.4 }, mat: Mat::Metal, color: crate::gfx::rgb3(STEEL), yaw: 0.0 });
    l.deco.push(Deco::Prop { top: vec3(0.0, 6.6, -36.8), shape: Shape::Box { hx: 0.4, hz: 6.5, h: 0.4 }, mat: Mat::Metal, color: crate::gfx::rgb3(STEEL), yaw: 0.0 });
    // the spindle: a stack of discs turning against each other
    let tiers = [(5.2, 0.6, -0.7), (4.0, 2.2, 0.9), (3.0, 3.8, -1.1), (2.2, 5.4, 1.4)];
    for (k, (r, top, rate)) in tiers.iter().enumerate() {
        let i = l.add(vec3(c.x, *top, c.z), Shape::Cyl { r: *r, h: 1.6, segs: 32 }, Mat::Metal, if k % 2 == 0 { STEEL } else { violet });
        l.moving(i, Motion::Spin { rate: *rate });
        if k == 0 {
            for b in 0..6 {
                let a = b as f32 / 6.0 * std::f32::consts::TAU;
                l.bit_on(i, vec3(a.cos() * 4.6, 0.8, a.sin() * 4.6));
            }
        }
    }
    l.checkpoints.push(vec3(c.x + 4.6, 0.6, c.z));
    l.core = Some(vec3(c.x, 6.6, c.z));
    // the laser head hangs off the spindle: a capsule on it
    l.block(vec3(c.x + 7.0, 5.0, c.z), 1.6, 1.6, 0.6, Mat::Metal, violet);
    l.lamp(vec3(c.x + 7.0, 4.3, c.z), 2.0, [1.0, 0.3, 0.3]);
    l.capsules.push((3, vec3(c.x + 7.0, 5.8, c.z), false));
    // the tray that slides out to an island
    let t = l.block(vec3(21.5, -0.6, c.z), 3.0, 2.4, 0.5, Mat::Stripes, WHITE);
    l.moving(t, Motion::Slide { off: vec3(6.0, 0.0, 0.0), period: 4.0, phase: 0.0 });
    l.block(vec3(33.5, 0.0, c.z), 3.0, 3.0, 3.0, Mat::Panel, [0.3, 0.3, 0.36]);
    l.capsules.push((2, vec3(33.5, 0.8, c.z), false));
    l.bit_line(vec3(31.5, 0.8, c.z - 2.0), vec3(31.5, 0.8, c.z + 2.0), 3);
    // bugs guard the tray
    l.bug(vec3(-3.0, 0.0, -3.0), vec3(3.0, 0.0, -3.0), 1.8);
    l.lamp(vec3(0.0, 8.0, c.z), 5.0, violet);
    backdrop(&mut l, violet, 70.0);
    l
}

fn forge() -> Level {
    let mut l = Level::new(
        Zone::Forge,
        Light { color: [0.95, 0.6, 0.75], sky: [0.5, 0.35, 0.5], ground: [0.2, 0.08, 0.15], fog: [0.1, 0.03, 0.08], fog_start: 30.0, fog_end: 100.0, ..light_default() },
    );
    l.sky = ([0.03, 0.0, 0.03], [0.22, 0.05, 0.16]);
    l.spawn = vec3(0.0, 0.0, 2.0);
    l.kill_y = -14.0;
    let pink = [1.0, 0.4, 0.6];
    l.block(vec3(0.0, 0.0, 0.0), 4.0, 4.0, 3.0, Mat::Metal, STEEL);
    l.hint(vec3(0.0, 0.0, 1.0), 3.0, "THE LUMEN FORGE: TRIANGLES IN, PIXELS OUT");
    marble_run(&mut l, vec3(12.0, 0.0, 0.0), false, true, pink);
    // the vertex stream: bobbing triangles
    for (k, (x, z)) in [(-2.0, -8.0), (2.0, -13.0), (-1.5, -18.0)].iter().enumerate() {
        let i = l.prism(vec3(*x, 0.0, *z), 2.6, 0.6, Mat::Panel, [0.4, 0.8, 1.0]);
        l.moving(i, Motion::Bob { amp: 0.7, period: 2.6, phase: k as f32 * 0.3 });
        l.yaw(i, k as f32 * 0.9);
        l.bit_on(i, vec3(0.0, 0.8, 0.0));
    }
    let i = l.prism(vec3(0.0, 0.4, -24.5), 3.6, 0.6, Mat::Panel, pink);
    l.moving(i, Motion::Spin { rate: 0.9 });
    l.bit_on(i, vec3(0.0, 0.8, 0.0));
    // a pillar beside the stream with a capsule
    l.block(vec3(-5.6, 2.0, -24.5), 1.2, 1.2, 8.0, Mat::Metal, STEEL);
    l.capsules.push((4, vec3(-5.6, 2.8, -24.5), false));
    // the paint floor
    l.block(vec3(0.0, 0.0, -31.0), 4.0, 3.0, 3.0, Mat::Metal, STEEL);
    l.checkpoints.push(vec3(0.0, 0.0, -31.0));
    l.hint(vec3(0.0, 0.0, -32.0), 3.0, "PAINT EVERY PIXEL TO BUILD THE BRIDGE");
    let n = PAINT_N;
    let size = 2.4;
    let z0 = -36.0;
    for y in 0..n {
        for x in 0..n {
            let p = vec3((x as f32 - (n as f32 - 1.0) / 2.0) * size, 0.0, z0 - y as f32 * size);
            let i = l.block(p, size / 2.0 - 0.06, size / 2.0 - 0.06, 0.6, Mat::Tile, [0.35, 0.36, 0.4]);
            l.kind(i, Kind::Paint((y * n + x) as u16));
        }
    }
    l.paint = vec![false; n * n];
    let far = z0 - (n as f32 - 1.0) * size;
    l.bug(vec3(-5.0, 0.0, -40.0), vec3(5.0, 0.0, -40.0), 1.6);
    l.bug(vec3(4.0, 0.0, -45.0), vec3(-4.0, 0.0, -45.0), 1.9);
    // an island off the floor's side
    l.block(vec3(10.6, 0.5, -42.0), 1.6, 1.6, 2.0, Mat::Metal, STEEL);
    l.capsules.push((5, vec3(10.6, 1.3, -42.0), false));
    // the bridge, rasterized once the floor is done
    for k in 0..5 {
        let i = l.block(vec3(0.0, 0.0, far - 3.0 - k as f32 * 2.4), 1.4, 1.15, 0.5, Mat::Tile, [0.4, 1.0, 1.0]);
        l.kind(i, Kind::Bridge(k));
        l.solids[i].active = false;
    }
    let core_z = far - 3.0 - 5.0 * 2.4 - 2.5;
    l.block(vec3(0.0, 0.5, core_z), 3.0, 3.0, 3.0, Mat::Metal, STEEL);
    l.core = Some(vec3(0.0, 1.7, core_z));
    l.lamp(vec3(0.0, 6.0, core_z), 5.0, pink);
    // the chrome orb over the forge, catching the light
    l.deco.push(Deco::Beam { pos: vec3(0.0, 9.0, -42.0), h: 0.0, color: pink });
    backdrop(&mut l, pink, 70.0);
    l
}

fn pad() -> Level {
    let mut l = Level::new(
        Zone::Pad,
        Light { color: [0.65, 0.8, 0.95], sky: [0.35, 0.5, 0.6], ground: [0.1, 0.16, 0.2], fog: [0.03, 0.08, 0.12], fog_start: 30.0, fog_end: 110.0, ..light_default() },
    );
    l.sky = ([0.01, 0.02, 0.05], [0.05, 0.14, 0.22]);
    l.spawn = vec3(0.0, 0.0, 2.0);
    l.kill_y = -14.0;
    let cyan = [0.3, 0.85, 1.0];
    let grey = [0.82, 0.84, 0.88];
    l.block(vec3(0.0, 0.0, 0.0), 5.0, 4.0, 3.0, Mat::Panel, grey);
    marble_run(&mut l, vec3(12.0, 0.0, 0.0), true, true, cyan);
    // the face buttons: bounce pads
    l.block(vec3(0.0, 0.0, -8.5), 4.2, 4.2, 3.0, Mat::Panel, grey);
    let face = [(0.0, -6.5, [0.2, 0.85, 0.75]), (2.0, -8.5, [1.0, 0.7, 0.2]), (-2.0, -8.5, [0.95, 0.4, 0.4]), (0.0, -10.5, [0.65, 0.45, 1.0])];
    for (x, z, c) in face {
        let i = l.cyl(vec3(x, 0.3, z), 0.9, 0.5, Mat::Panel, c);
        l.face_pads.push(i);
        l.kind(i, Kind::Bounce(if x == 0.0 && z < -10.0 { 22.0 } else { 15.0 }));
    }
    l.hint(vec3(0.0, 0.0, -5.0), 3.0, "THE BUTTONS ARE SPRINGS: THE BACK ONE GOES HIGHEST");
    l.block(vec3(0.0, 7.0, -13.5), 1.8, 1.4, 0.6, Mat::Panel, cyan);
    l.capsules.push((6, vec3(0.0, 7.8, -13.5), false));
    l.bit_line(vec3(0.0, 2.0, -10.5), vec3(0.0, 6.0, -10.5), 4);
    // the ghost path: only the controller's screen shows it properly
    l.hint(vec3(0.0, 0.0, -12.3), 3.0, "INVISIBLE PATH: LOOK AT YOUR CONTROLLER'S SCREEN");
    let path = [(0.0, -15.5), (2.5, -18.5), (2.5, -22.0), (-0.5, -24.5), (-3.5, -27.0), (-3.5, -30.5), (-0.5, -33.5), (1.5, -37.0)];
    for (k, (x, z)) in path.iter().enumerate() {
        let i = l.block(vec3(*x, 0.0, *z), 1.3, 1.3, 0.4, Mat::Tile, cyan);
        l.kind(i, Kind::Ghost);
        if k % 2 == 1 {
            l.bit(vec3(*x, 0.8, *z));
        }
    }
    // a branch to a capsule
    for (x, z) in [(5.5, -22.5), (8.5, -22.5)] {
        let i = l.block(vec3(x, 0.0, z), 1.2, 1.2, 0.4, Mat::Tile, cyan);
        l.kind(i, Kind::Ghost);
    }
    l.block(vec3(11.5, 0.3, -22.5), 1.4, 1.4, 1.0, Mat::Panel, grey);
    l.capsules.push((7, vec3(11.5, 1.1, -22.5), false));
    l.block(vec3(0.0, 0.0, -42.0), 3.5, 3.0, 3.0, Mat::Panel, grey);
    l.checkpoints.push(vec3(0.0, 0.0, -42.0));
    // the d-pad: a turning cross
    let dc = vec3(0.0, 0.0, -53.0);
    let a = l.block(dc, 6.0, 1.3, 0.8, Mat::Panel, [0.25, 0.26, 0.3]);
    l.moving(a, Motion::Spin { rate: 0.55 });
    let b = l.block(dc, 1.3, 6.0, 0.8, Mat::Panel, [0.25, 0.26, 0.3]);
    l.moving(b, Motion::Spin { rate: 0.55 });
    for k in [-4.5, 4.5] {
        l.bit_on(a, vec3(k, 0.8, 0.0));
        l.bit_on(b, vec3(0.0, 0.8, k));
    }
    l.bug(vec3(-2.5, 0.0, -43.0), vec3(2.5, 0.0, -43.0), 1.5);
    l.block(vec3(0.0, 0.0, -64.0), 3.0, 3.0, 3.0, Mat::Panel, grey);
    l.checkpoints.push(vec3(0.0, 0.0, -64.0));
    // the analogue stick: a spring at its foot
    let i = l.cyl(vec3(0.0, 0.3, -62.0), 0.9, 0.5, Mat::Panel, [0.2, 0.85, 0.75]);
    l.kind(i, Kind::Bounce(19.0));
    l.cyl(vec3(0.0, 5.0, -68.5), 1.0, 8.0, Mat::Metal, STEEL);
    l.cyl(vec3(0.0, 5.6, -68.5), 2.6, 0.6, Mat::Panel, [0.2, 0.2, 0.24]);
    l.core = Some(vec3(0.0, 6.8, -68.5));
    l.lamp(vec3(0.0, 10.0, -68.5), 5.0, cyan);
    backdrop(&mut l, cyan, 80.0);
    l
}
