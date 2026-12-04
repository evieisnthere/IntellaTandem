//! The game: loading, the title, the race and the results.

use common::{self as c, mat, Path, V3};
use tandem::cmd;
use tandem::disc;
use tandem::gpu::Texture;
use tandem::math::{vec3, Mat4, Vec3};
use tandem::{buttons, Pad};

use crate::craft::{self, Controls, Craft};
use crate::gfx::{self, rgba, Align, CVtx, Font, Gfx, Pass, Vtx};
use crate::stream::{SlotState, Streamer};
use crate::world::{self, World};

pub const LAPS: u32 = 3;
/// Seconds on the title before the demo starts.
const ATTRACT_AFTER: f32 = 20.0;
const FAR: f32 = 760.0;

pub struct Assets {
    pub path: Path,
    pub mats: Vec<Texture>,
    pub water: Texture,
    pub env: Texture,
    pub livery: Texture,
    pub glow: Texture,
    pub skyline: Texture,
    pub hud: Font,
    pub big: Font,
    pub small: Font,
    pub model: Vec<CVtx>,
}

fn wait_frame(g: &mut Gfx, progress: f32) {
    g.begin();
    g.b().clear_target(cmd::CLEAR_COLOR | cmd::CLEAR_DEPTH, tandem::gpu::rgb(4, 6, 14), 1.0);
    g.rect(220.0, 300.0, 200.0, 3.0, rgba(1.0, 1.0, 1.0, 0.15));
    g.rect(220.0, 300.0, 200.0 * progress, 3.0, rgba(0.35, 0.95, 1.0, 1.0));
    g.end();
}

fn load_file(g: &mut Gfx, name: &str, progress: f32) -> Vec<u8> {
    let raw = disc::load(name, || wait_frame(g, progress)).unwrap_or_else(|| panic!("missing {}", name));
    if name.ends_with(".LZ") {
        tandem::lumen::lz::decompress(&raw).unwrap_or_else(|| panic!("corrupt {}", name))
    } else {
        raw
    }
}

fn load(g: &mut Gfx) -> Assets {
    let names: Vec<String> = mat::NAMES.iter().map(|n| format!("TEX/{}.LZ", n.to_uppercase())).collect();
    let total = names.len() as f32 + 9.0;
    let mut k = 0.0;
    let mut next = |g: &mut Gfx, name: &str| {
        k += 1.0;
        load_file(g, name, k / total)
    };
    let path = Path::decode(&next(g, "TRACK/PATH.BIN")).expect("path");
    let mut mats = Vec::new();
    for n in &names {
        mats.push(gfx::load_texture(&next(g, n)).expect("texture"));
    }
    let mut tex = |g: &mut Gfx, n: &str| gfx::load_texture(&next(g, n)).expect("texture");
    let water = tex(g, "TEX/WATER.LZ");
    let env = tex(g, "TEX/ENV.LZ");
    let livery = tex(g, "TEX/CRAFT.LZ");
    let glow = tex(g, "TEX/GLOW.LZ");
    let skyline = tex(g, "TEX/SKYLINE.LZ");
    let hud = Font::load(&next(g, "FONT/HUD.LZ")).expect("font");
    let big = Font::load(&next(g, "FONT/BIG.LZ")).expect("font");
    let small = Font::load(&next(g, "FONT/SMALL.LZ")).expect("font");
    Assets { path, mats, water, env, livery, glow, skyline, hud, big, small, model: craft::model() }
}

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Title,
    Countdown(f32),
    Racing,
    Finished(f32),
}

struct Camera {
    pos: V3,
    look: V3,
    fov: f32,
}

pub struct Race {
    phase: Phase,
    crafts: Vec<Craft>,
    skill: Vec<f32>,
    time: f32,
    lap_start: f32,
    best_lap: Option<f32>,
    last_lap: Option<f32>,
    cam: Camera,
    shake: f32,
    /// Attract mode: the computer drives every craft.
    pub attract: bool,
}

const RIVALS: [(&str, [f32; 3], f32); 5] = [
    ("VEGA", [1.0, 0.35, 0.45], 1.0),
    ("KIRA", [0.35, 0.85, 1.0], 0.985),
    ("MOSS", [0.45, 1.0, 0.5], 0.965),
    ("AXEL", [1.0, 0.75, 0.25], 0.95),
    ("RIO", [0.75, 0.5, 1.0], 0.935),
];

impl Race {
    fn new(path: &Path) -> Race {
        let len = path.length();
        let mut crafts = Vec::new();
        let mut skill = Vec::new();
        // grid: two by two behind the line, the player starts last
        for (i, (name, col, sk)) in RIVALS.iter().enumerate() {
            let row = i / 2;
            let x = if i % 2 == 0 { -5.0 } else { 5.0 };
            crafts.push(Craft::new(name, *col, -14.0 - row as f32 * 14.0, x));
            skill.push(*sk);
        }
        let player = Craft::new("YOU", [0.92, 0.94, 1.0], -14.0 - 3.0 * 14.0, 0.0);
        let _ = len;
        crafts.insert(0, player);
        skill.insert(0, 1.0);
        let s = path.eval(crafts[0].dist);
        Race {
            phase: Phase::Title,
            crafts,
            skill,
            time: 0.0,
            lap_start: 0.0,
            best_lap: None,
            last_lap: None,
            cam: Camera { pos: c::add(s.pos, [0.0, 4.0, 0.0]), look: s.pos, fov: 1.05 },
            shake: 0.0,
            attract: false,
        }
    }

    /// Lap number: 0 on the grid (behind the line), 1 after crossing it.
    fn lap(&self, i: usize, len: f32) -> u32 {
        ((self.crafts[i].dist / len).floor() + 1.0).max(0.0) as u32
    }

    fn position(&self, i: usize) -> usize {
        let d = self.crafts[i].dist;
        1 + self.crafts.iter().enumerate().filter(|(j, cr)| *j != i && cr.dist > d).count()
    }

    fn ai(&self, i: usize, path: &Path) -> Controls {
        let cr = &self.crafts[i];
        let look = 30.0 + cr.speed * 0.6;
        let k_near = Craft::curvature(path, cr.dist + 15.0);
        let k_far = Craft::curvature(path, cr.dist + look);
        let s = path.eval(cr.dist);
        let half = s.width * 0.5 - 2.5;
        // take the inside of the coming corner
        let lane = ((i as f32 * 1.7).sin()) * 0.25;
        let target_x = ((k_far * 900.0).clamp(-0.7, 0.7) + lane) * half;
        let desired = ((target_x - cr.x) / 40.0).atan();
        let along = cr.speed * cr.vang.cos();
        let turn_rate = (1.5 - 0.5 * (cr.speed / craft::TOP_SPEED).min(1.3)) * (cr.speed / 40.0).min(1.0);
        let mut steer = (desired - cr.yaw) * 3.0;
        if turn_rate > 0.01 {
            steer += k_near * along / turn_rate;
        }
        // corner speed
        let kmax = (1..6).map(|s| Craft::curvature(path, cr.dist + s as f32 * look * 0.35).abs()).fold(0.0f32, f32::max);
        let skill = self.skill[i];
        let vlim = if kmax > 1e-4 { (62.0 / kmax).sqrt() * skill } else { 999.0 };
        // a little rubber band: nobody runs away with it, nobody is lost
        let gap = self.crafts[0].dist - cr.dist;
        let band = (gap / 400.0).clamp(-0.06, 0.08);
        let top = craft::TOP_SPEED * (skill + band);
        let want = vlim.min(top);
        Controls {
            steer: steer.clamp(-1.0, 1.0),
            throttle: if cr.speed < want { 1.0 } else { 0.0 },
            brake: if cr.speed > want * 1.08 { 0.6 } else { 0.0 },
            drift: if kmax > 0.012 && cr.speed > want { k_far.signum() } else { 0.0 },
        }
    }

    fn step(&mut self, path: &Path, pad: &Pad, dt: f32) {
        let len = path.length();
        let racing = matches!(self.phase, Phase::Racing | Phase::Finished(_));
        if racing {
            self.time += dt;
        }
        for i in 0..self.crafts.len() {
            let ctl = if !racing {
                Controls::default()
            } else if i == 0 && self.crafts[0].finished.is_none() && !self.attract {
                let mut steer = pad.lx;
                if pad.held(buttons::LEFT) {
                    steer = -1.0;
                }
                if pad.held(buttons::RIGHT) {
                    steer = 1.0;
                }
                let throttle = if pad.held(buttons::I) { 1.0 } else { pad.rt };
                let brake = if pad.held(buttons::II) { 1.0 } else { pad.lt };
                let drift = if pad.held(buttons::L1) { -1.0 } else if pad.held(buttons::R1) { 1.0 } else { 0.0 };
                Controls { steer, throttle, brake, drift }
            } else {
                self.ai(i, path)
            };
            let before = self.lap(i, len);
            self.crafts[i].step(path, ctl, dt);
            let after = self.lap(i, len);
            if i == 0 && after > before && before >= 1 && !self.attract {
                let lt = self.time - self.lap_start;
                self.lap_start = self.time;
                self.last_lap = Some(lt);
                if self.best_lap.is_none_or(|b| lt < b) {
                    self.best_lap = Some(lt);
                }
            }
            if after > LAPS && self.crafts[i].finished.is_none() {
                self.crafts[i].finished = Some(self.time);
            }
        }
        // craft-to-craft contact
        let n = self.crafts.len();
        for a in 0..n {
            for b in a + 1..n {
                let dd = self.crafts[b].dist - self.crafts[a].dist;
                let dx = self.crafts[b].x - self.crafts[a].x;
                if dd.abs() < 4.6 && dx.abs() < 2.4 {
                    let push = (2.4 - dx.abs()) * 0.5 * if dx >= 0.0 { 1.0 } else { -1.0 };
                    self.crafts[a].x -= push;
                    self.crafts[b].x += push;
                    let (va, vb) = (self.crafts[a].speed, self.crafts[b].speed);
                    let (front, back) = if dd > 0.0 { (b, a) } else { (a, b) };
                    let closing = if dd > 0.0 { va > vb } else { vb > va };
                    if closing {
                        let avg = (va + vb) * 0.5;
                        self.crafts[back].speed = avg * 0.97;
                        self.crafts[front].speed = avg * 1.01;
                    }
                    if a == 0 || b == 0 {
                        self.shake = 0.4;
                    }
                }
            }
        }
        if self.crafts[0].scrape > 0.2 {
            self.shake = self.shake.max(0.25);
        }
        self.shake = (self.shake - dt).max(0.0);
        if let Phase::Racing = self.phase {
            if self.crafts[0].finished.is_some() {
                self.phase = Phase::Finished(0.0);
            }
        }
    }

    fn update_camera(&mut self, path: &Path, t: f32, dt: f32) {
        let (pos, _r, up, fwd) = self.crafts[0].frame(path, t);
        let (target_pos, target_look) = match self.phase {
            Phase::Title => {
                // a slow orbit round the grid
                let a = t * 0.12 + 2.2;
                let s = path.eval(self.crafts[0].dist + 18.0);
                let p = c::add(s.pos, [a.cos() * 30.0, 6.0 + (t * 0.3).sin() * 2.0, a.sin() * 30.0]);
                (p, c::add(s.pos, [0.0, 1.5, 0.0]))
            }
            _ => {
                let s = path.eval(self.crafts[0].dist);
                let back = 8.5 + self.crafts[0].speed * 0.012;
                let p = c::add(c::add(pos, c::mul(fwd, -back)), c::mul(c::add(up, s.up), 1.6));
                (p, c::add(c::add(pos, c::mul(fwd, 22.0)), c::mul(up, 0.8)))
            }
        };
        let k = if matches!(self.phase, Phase::Title) { 1.0 } else { (dt * 9.0).min(1.0) };
        self.cam.pos = c::lerp(self.cam.pos, target_pos, k);
        self.cam.look = c::lerp(self.cam.look, target_look, (dt * 12.0).min(1.0));
        let speed_fov = 1.0 + (self.crafts[0].speed / craft::BOOST_SPEED).min(1.0) * 0.32 + if self.crafts[0].boost > 0.0 { 0.06 } else { 0.0 };
        self.cam.fov += (speed_fov - self.cam.fov) * (dt * 3.0).min(1.0);
    }
}

fn v3(a: V3) -> Vec3 {
    vec3(a[0], a[1], a[2])
}

/// Draws streamed sections: opaque batches, or additive ones.
fn draw_sections(g: &mut Gfx, st: &mut Streamer, a: &Assets, vp: &Mat4, cam: V3, fwd: V3, additive: bool, t: f32) {
    g.pass(if additive { Pass::Add } else { Pass::World }, vp);
    let fence = g.frame_fence.wrapping_add(1);
    for s in &mut st.slots {
        let SlotState::Ready(v) = s.state else { continue };
        let to = c::sub(v.center, cam);
        let dist = c::len(to);
        if dist - v.radius > FAR || c::dot(to, fwd) < -v.radius {
            continue;
        }
        s.fence = fence;
        let base = s.buf.bytes().as_ptr() as u32;
        for k in 0..v.batches {
            let (m, first, count) = v.batch(s.buf.bytes(), k);
            let is_add = m == mat::BOOST || m == mat::NEON;
            if is_add != additive {
                continue;
            }
            let flags = if m == mat::NEON { cmd::TEX_BILINEAR | cmd::TEX_CLAMP_V | cmd::TEX_CLAMP_U } else { cmd::TEX_BILINEAR };
            if m == mat::BOOST {
                g.scroll(0.0, -t * 2.0);
            }
            a.mats[m as usize].bind(g.b(), 0, flags);
            let vb = base + v.vert_off as u32;
            let ib = base + v.idx_off as u32 + first * 2;
            g.b().draw_indexed(cmd::PRIM_TRIANGLES, vb, ib, count);
            if m == mat::BOOST {
                g.scroll(0.0, 0.0);
            }
        }
    }
}

fn draw_crafts(g: &mut Gfx, race: &Race, a: &Assets, vp: &Mat4, view: &Mat4, t: f32) {
    let Some(model) = g.push(&a.model) else { return };
    g.pass(Pass::Craft, vp);
    a.livery.bind(g.b(), 0, cmd::TEX_BILINEAR);
    a.env.bind(g.b(), 1, cmd::TEX_BILINEAR | cmd::TEX_CLAMP_U | cmd::TEX_CLAMP_V);
    let sun = c::norm(world::SUN);
    for cr in &race.crafts {
        let (pos, right, up, fwd) = cr.frame(&a.path, t);
        let back = c::mul(fwd, -1.0);
        let m = Mat4([
            [right[0], up[0], back[0], pos[0]],
            [right[1], up[1], back[1], pos[1]],
            [right[2], up[2], back[2], pos[2]],
            [0.0, 0.0, 0.0, 1.0],
        ]);
        let mvp = *vp * m;
        let mv = *view * m;
        let light = [c::dot(right, sun), c::dot(up, sun), c::dot(back, sun)];
        let col = cr.color;
        let b = g.b();
        b.vconst(0, &mvp.rows());
        b.vconst(8, &[mv.0[0], mv.0[1], mv.0[2]]);
        b.vconst(11, &[[0.5, -0.5, 0.5, 0.5], [light[0], light[1], light[2], 0.0], [0.0; 4], [col[0] * 0.95, col[1] * 0.85, col[2] * 0.8, 1.0], [col[0] * 0.45, col[1] * 0.45, col[2] * 0.55, 1.0]]);
        b.pconst(2, &[[0.55, 0.0, 0.0, 0.0]]);
        b.draw(cmd::PRIM_TRIANGLES, model, a.model.len() as u32);
    }
}

fn draw_glows(g: &mut Gfx, race: &Race, a: &Assets, vp: &Mat4, cam: V3, cam_right: V3, cam_up: V3, t: f32) {
    let mut v: Vec<Vtx> = Vec::new();
    for cr in &race.crafts {
        let (pos, right, up, fwd) = cr.frame(&a.path, t);
        let boost = cr.boost > 0.0;
        let heat = (cr.speed / craft::TOP_SPEED).min(1.0);
        for e in craft::ENGINES {
            let p = c::add(c::add(c::add(pos, c::mul(right, e[0])), c::mul(up, e[1])), c::mul(fwd, -e[2]));
            let (r, gg, b) = if boost { (1.0, 0.55, 0.9) } else { (0.45, 0.85, 1.0) };
            let flicker = 0.85 + 0.15 * (t * 40.0 + e[0] * 9.0).sin();
            world::sprite(&mut v, p, cam_right, cam_up, 1.6 + heat * 1.2, rgba(r, gg, b, flicker));
            // trail
            let len = 2.0 + heat * if boost { 16.0 } else { 7.0 };
            let tail = c::sub(p, c::mul(fwd, len));
            world::streak(&mut v, p, tail, cam, 0.7, rgba(r, gg, b, 0.7 * heat), rgba(r, gg, b, 0.0));
        }
    }
    g.pass(Pass::Add, vp);
    a.glow.bind(g.b(), 0, cmd::TEX_BILINEAR | cmd::TEX_CLAMP_U | cmd::TEX_CLAMP_V);
    g.tris(&v);
}

fn fmt_time(t: f32) -> String {
    let ms = (t * 1000.0) as u32;
    format!("{}:{:02}.{:03}", ms / 60000, ms / 1000 % 60, ms % 1000)
}

fn ordinal(n: usize) -> &'static str {
    match n {
        1 => "1ST",
        2 => "2ND",
        3 => "3RD",
        4 => "4TH",
        5 => "5TH",
        _ => "6TH",
    }
}

fn draw_hud(g: &mut Gfx, race: &Race, a: &Assets, stream: &Streamer) {
    let white = rgba(1.0, 1.0, 1.0, 1.0);
    let cyan = rgba(0.35, 0.95, 1.0, 1.0);
    let len = a.path.length();
    match race.phase {
        Phase::Title => {
            let t = race.time;
            g.rect(0.0, 150.0, 640.0, 120.0, rgba(0.02, 0.02, 0.08, 0.45));
            g.text_shadow(&a.big, "LUMEN PRIX", 320.0, 222.0, 1.0, white, Align::Center);
            g.text(&a.small, "HARBOUR LOOP  /  3 LAPS", 320.0, 254.0, 1.0, cyan, Align::Center);
            let blink = if (t * 2.0).fract() < 0.6 { 1.0 } else { 0.25 };
            g.text_shadow(&a.hud, "PRESS START", 320.0, 380.0, 0.9, rgba(1.0, 1.0, 1.0, blink), Align::Center);
            g.text(&a.small, "I accelerate   II brake   L1/R1 air brakes", 320.0, 450.0, 0.85, rgba(1.0, 1.0, 1.0, 0.6), Align::Center);
            return;
        }
        Phase::Countdown(t) => {
            let n = 3 - t.floor() as i32;
            let s = if n > 0 { format!("{}", n) } else { "GO".to_string() };
            let f = t.fract();
            let scale = 1.4 - f * 0.4;
            g.text_shadow(&a.big, &s, 320.0, 250.0, scale, rgba(1.0, 1.0, 1.0, 1.0 - f * 0.6), Align::Center);
        }
        _ => {}
    }
    if race.attract {
        let blink = if (race.time * 1.5).fract() < 0.6 { 1.0 } else { 0.3 };
        g.text_shadow(&a.big, "LUMEN PRIX", 320.0, 70.0, 0.55, white, Align::Center);
        g.text_shadow(&a.hud, "DEMO  -  PRESS START", 320.0, 440.0, 0.8, rgba(1.0, 1.0, 1.0, blink), Align::Center);
        return;
    }
    let p = &race.crafts[0];
    // speed, bottom right
    let kmh = p.kmh() as u32;
    g.text_shadow(&a.big, &format!("{}", kmh), 600.0, 452.0, 0.75, white, Align::Right);
    g.text_shadow(&a.small, "KM/H", 606.0, 452.0, 0.9, cyan, Align::Left);
    let bar = (p.speed / craft::BOOST_SPEED).min(1.0);
    g.rect(440.0, 460.0, 190.0, 4.0, rgba(1.0, 1.0, 1.0, 0.18));
    g.rect(440.0, 460.0, 190.0 * bar, 4.0, if p.boost > 0.0 { rgba(1.0, 0.45, 0.85, 1.0) } else { cyan });
    // position and lap, top left
    let pos = race.position(0);
    g.text_shadow(&a.big, ordinal(pos), 24.0, 70.0, 0.8, white, Align::Left);
    let lap = race.lap(0, len).clamp(1, LAPS);
    g.text_shadow(&a.hud, &format!("LAP {}/{}", lap, LAPS), 26.0, 102.0, 0.85, cyan, Align::Left);
    // times, top right
    let cur = if p.finished.is_some() { race.last_lap.unwrap_or(0.0) } else { race.time - race.lap_start };
    g.text_shadow(&a.hud, &fmt_time(race.time), 616.0, 44.0, 0.95, white, Align::Right);
    g.text_shadow(&a.small, &format!("LAP  {}", fmt_time(cur)), 616.0, 66.0, 0.9, rgba(1.0, 1.0, 1.0, 0.75), Align::Right);
    if let Some(b) = race.best_lap {
        g.text_shadow(&a.small, &format!("BEST {}", fmt_time(b)), 616.0, 84.0, 0.9, rgba(1.0, 0.85, 0.4, 0.9), Align::Right);
    }
    if p.boost > 0.0 {
        g.text_shadow(&a.hud, "BOOST", 320.0, 430.0, 0.9, rgba(1.0, 0.5, 0.9, 1.0), Align::Center);
    }
    if let Phase::Finished(t) = race.phase {
        let al = (t / 0.5).min(1.0);
        g.rect(0.0, 170.0, 640.0, 110.0, rgba(0.02, 0.02, 0.08, 0.55 * al));
        g.text_shadow(&a.big, "FINISH", 320.0, 228.0, 1.0, rgba(1.0, 1.0, 1.0, al), Align::Center);
        g.text_shadow(&a.hud, &format!("{} PLACE  /  {}", ordinal(pos), fmt_time(p.finished.unwrap_or(0.0))), 320.0, 262.0, 0.9,
                      rgba(0.35, 0.95, 1.0, al), Align::Center);
    }
    let _ = stream;
}

pub fn run() {
    tandem::log("Lumen Prix booting");
    let mut g = Gfx::new();
    let a = load(&mut g);
    tandem::log(&format!("track {:.0} m, {} samples", a.path.length(), a.path.samples.len()));
    let mut st = Streamer::new(a.path.sections());
    let world = World::new();
    let mut race = Race::new(&a.path);
    let mut prev = Pad::default();
    let dt = 1.0 / 60.0;
    let mut t = 0.0f32;
    loop {
        let pad = Pad::read();
        t += dt;
        match race.phase {
            Phase::Title => {
                race.time += dt;
                if pad.pressed(&prev, buttons::START) || pad.pressed(&prev, buttons::I) {
                    race = Race::new(&a.path);
                    race.phase = Phase::Countdown(0.0);
                } else if race.time > ATTRACT_AFTER {
                    race = Race::new(&a.path);
                    race.attract = true;
                    race.phase = Phase::Countdown(2.0);
                }
            }
            Phase::Countdown(ct) => {
                let ct = ct + dt;
                race.phase = if ct >= 3.0 { Phase::Racing } else { Phase::Countdown(ct) };
            }
            Phase::Racing => {
                if race.attract && (pad.buttons != 0 || race.time > 75.0) {
                    race = Race::new(&a.path);
                }
            }
            Phase::Finished(ft) => {
                race.phase = Phase::Finished(ft + dt);
                if ft > 2.0 && (pad.pressed(&prev, buttons::START) || pad.pressed(&prev, buttons::I)) {
                    race = Race::new(&a.path);
                }
            }
        }
        prev = pad;
        race.step(&a.path, &pad, dt);
        race.update_camera(&a.path, t, dt);

        // streaming follows the camera
        let len = a.path.length();
        let (cam_d, _, _) = a.path.locate(race.cam.pos, race.crafts[0].dist.rem_euclid(len));
        let sec = (cam_d / c::STEP) as usize / c::SECTION_SAMPLES;
        let fifo = &g.fifo;
        st.update(sec.min(st.count().saturating_sub(1)), |f| fifo.reached(f));

        // camera matrices
        let mut cam = race.cam.pos;
        if race.shake > 0.0 {
            let s = race.shake * 0.25;
            cam = c::add(cam, [(t * 71.0).sin() * s, (t * 53.0).cos() * s, 0.0]);
        }
        let view = Mat4::look_at(v3(cam), v3(race.cam.look), Vec3::UP);
        let view_rot = Mat4::look_at(Vec3::ZERO, v3(c::sub(race.cam.look, cam)), Vec3::UP);
        let proj = Mat4::perspective(race.cam.fov, 4.0 / 3.0, 0.5, 2000.0);
        let vp = proj * view;
        let vp_rot = proj * view_rot;
        let fwd = c::norm(c::sub(race.cam.look, cam));
        let cam_right = c::norm(c::cross(fwd, [0.0, 1.0, 0.0]));
        let cam_up = c::cross(cam_right, fwd);

        g.begin();
        let fogc = world::fog_color(fwd);
        g.fog_color = fogc;
        let clear = tandem::lumen::tex::argb((fogc[0] * 255.0) as u8, (fogc[1] * 255.0) as u8, (fogc[2] * 255.0) as u8, 255);
        g.b().clear_target(cmd::CLEAR_COLOR | cmd::CLEAR_DEPTH, clear, 1.0);
        world.draw_sky(&mut g, &vp_rot, cam, &a.skyline, &a.glow, t);
        g.set_fog(140.0, FAR);
        world.draw_ground(&mut g, &vp, cam, &a.mats[mat::CONCRETE as usize], &a.water, t, FAR);
        draw_sections(&mut g, &mut st, &a, &vp, cam, fwd, false, t);
        draw_crafts(&mut g, &race, &a, &vp, &view, t);
        g.set_fog(140.0, FAR);
        draw_sections(&mut g, &mut st, &a, &vp, cam, fwd, true, t);
        draw_glows(&mut g, &race, &a, &vp, cam, cam_right, cam_up, t);
        draw_hud(&mut g, &race, &a, &st);
        g.end();
        tandem::vsync();
    }
}
