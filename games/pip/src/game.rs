//! The game: loading, the title, playing an area (camera, rules, effects),
//! moving between areas, the HUD and the saves.

use tandem::cmd;
use tandem::disc::{self, cd, Bay, DmaBuf, Status};
use tandem::gpu::Texture;
use tandem::math::{vec3, Mat4, Vec3};
use tandem::{buttons, Pad};

#[path = "eggs.rs"]
mod eggs;

use crate::audio::{Audio, Fx};
use crate::gfx::{self, rgba, Align, Font, Gfx, Mesh, Pass, V};
use crate::lcd::{PadScreen, View};
use crate::levels::{self, PAINT_N};
use crate::mesh;
use crate::physics::{self, Ball};
use crate::player::{self, Face, Input, Model, Pip};
use crate::world::{Deco, Kind, Level, Mat, Motion, Shape, Zone};

pub struct Tex {
    pub mats: [Texture; Mat::COUNT],
    pub face: Texture,
    pub env: Texture,
    pub glow: Texture,
    pub ring: Texture,
    pub shadow: Texture,
    pub star: Texture,
    pub panel: Texture,
    pub metal: Texture,
}

pub struct Fonts {
    pub hud: Font,
    pub big: Font,
    pub small: Font,
}

pub const ARTIFACTS: [&str; 8] = [
    "CLOCK CRYSTAL, 2002",
    "PROTOTYPE PAD, 2001",
    "LAUNCH DISC, 2003",
    "LASER SLED, 2003",
    "LUMEN DEV KIT, 2002",
    "TEST PATTERN ROM, 2003",
    "NETWORK MODULE, 2004",
    "TANDEM SLIM, 2006",
];

// ------------------------------------------------------------ loading

fn wait_frame(g: &mut Gfx, progress: f32) {
    g.begin();
    g.b().clear_target(cmd::CLEAR_COLOR | cmd::CLEAR_DEPTH, tandem::gpu::rgb(3, 8, 10), 1.0);
    g.rect(240.0, 300.0, 160.0, 4.0, rgba(1.0, 1.0, 1.0, 0.15));
    g.rect(240.0, 300.0, 160.0 * progress, 4.0, rgba(0.35, 0.95, 1.0, 1.0));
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

fn load(g: &mut Gfx) -> (Tex, Fonts) {
    let names = ["PCB", "CHIP", "METAL", "PANEL", "TILE", "DISC", "STRIPES", "FACE", "ENV", "GLOW", "RING", "SHADOW", "STAR"];
    let total = names.len() as f32 + 3.0;
    let mut t: Vec<Texture> = Vec::new();
    for (k, n) in names.iter().enumerate() {
        let b = load_file(g, &format!("TEX/{}.LZ", n), k as f32 / total);
        t.push(gfx::load_texture(&b).expect("texture"));
    }
    let hud = Font::load(&load_file(g, "FONT/HUD.LZ", 0.85)).expect("font");
    let big = Font::load(&load_file(g, "FONT/BIG.LZ", 0.9)).expect("font");
    let small = Font::load(&load_file(g, "FONT/SMALL.LZ", 0.95)).expect("font");
    let mut it = t.into_iter();
    let mut next = || it.next().unwrap();
    let mats = [next(), next(), next(), next(), next(), next(), next()];
    let face = next();
    let env = next();
    let glow = next();
    let ring = next();
    let shadow = next();
    let star = next();
    // the marble's shell and spare copies for chrome
    let panel = Texture::raw(mats[3].format, mats[3].lw, mats[3].lh, mats[3].data.clone(), mats[3].palette.clone());
    let metal = Texture::raw(mats[2].format, mats[2].lw, mats[2].lh, mats[2].data.clone(), mats[2].palette.clone());
    (Tex { mats, face, env, glow, ring, shadow, star, panel, metal }, Fonts { hud, big, small })
}

// ------------------------------------------------------------ saves

#[derive(Clone, Copy, Default)]
pub struct Progress {
    pub cores: u8,
    pub capsules: u8,
    pub bits: u32,
    pub best_run: [f32; 5],
    pub bowled: u32,
}

impl Progress {
    fn load() -> Progress {
        let Some(b) = tandem::save::read("progress") else { return Progress::default() };
        if b.len() < 30 {
            return Progress::default();
        }
        let f = |i: usize| f32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
        let u = |i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
        Progress { cores: b[0], capsules: b[1], bits: u(2), best_run: [f(6), f(10), f(14), f(18), f(22)], bowled: u(26) }
    }

    fn save(&self) {
        let mut b = vec![self.cores, self.capsules];
        b.extend_from_slice(&self.bits.to_le_bytes());
        for t in self.best_run {
            b.extend_from_slice(&t.to_le_bytes());
        }
        b.extend_from_slice(&self.bowled.to_le_bytes());
        if tandem::save::write("progress", &b).is_err() {
            tandem::log("could not save");
        }
    }
}

// ------------------------------------------------------------ scene

/// Meshes for an area, built when it loads.
struct Scene {
    /// Static solids and props merged per material.
    statics: Vec<(usize, Mesh)>,
    /// Each moving (or special) solid's own mesh, around its origin.
    dynamic: Vec<Option<Mesh>>,
    /// Painted versions of the paint tiles.
    painted: Vec<Option<Mesh>>,
    /// Glowing floor traces (additive).
    traces: Mesh,
    sky: Mesh,
}

fn build_scene(level: &Level) -> Scene {
    let mut groups: Vec<Vec<Mesh>> = (0..Mat::COUNT).map(|_| vec![Mesh::default()]).collect();
    let mut put = |mat: Mat, m: Mesh| {
        let g = &mut groups[mat.index()];
        if g.last().is_some_and(|last| last.v.len() + m.v.len() > 60_000) {
            g.push(Mesh::default());
        }
        g.last_mut().unwrap().add(&m);
    };
    let mut dynamic = Vec::new();
    let mut painted = Vec::new();
    for s in &level.solids {
        let mut m = mesh::solid(s.shape, s.color, s.mat.map());
        if s.dynamic() {
            painted.push(if let Kind::Paint(i) = s.kind {
                let mut p = mesh::solid(s.shape, gfx::rgb3(levels::paint_color(i as usize)), s.mat.map());
                p.tint(gfx::rgb3(levels::paint_color(i as usize)));
                Some(p)
            } else {
                None
            });
            dynamic.push(Some(m));
        } else {
            m.transform(&(Mat4::translate(s.pos) * Mat4::rotate_y(s.yaw)));
            put(s.mat, m);
            dynamic.push(None);
            painted.push(None);
        }
    }
    for d in &level.deco {
        if let Deco::Prop { top, shape, mat, color, yaw } = d {
            let mut m = mesh::solid(*shape, *color, mat.map());
            m.transform(&(Mat4::translate(*top) * Mat4::rotate_y(*yaw)));
            put(*mat, m);
        }
    }
    let mut traces = Mesh::default();
    for d in &level.deco {
        if let Deco::Trace { a, b, w, color } = d {
            traces.add(&mesh::strip(*a, *b, *w, rgba(color[0] * 0.8, color[1] * 0.8, color[2] * 0.8, 1.0)));
        }
    }
    let statics = groups.into_iter().enumerate().flat_map(|(i, ms)| ms.into_iter().filter(|m| !m.is_empty()).map(move |m| (i, m))).collect();
    // sky dome coloured by height
    let mut sky = mesh::sphere(Vec3::ZERO, 240.0, 16, 10, 0);
    let (top, hor) = level.sky;
    for v in &mut sky.v {
        let t = (v.p[1] / 240.0).clamp(-1.0, 1.0);
        let k = t.max(0.0).powf(0.6);
        let c = if t >= 0.0 { [hor[0] + (top[0] - hor[0]) * k, hor[1] + (top[1] - hor[1]) * k, hor[2] + (top[2] - hor[2]) * k] } else { [hor[0] * 0.5, hor[1] * 0.5, hor[2] * 0.5] };
        v.c = gfx::rgb3(c);
    }
    Scene { statics, dynamic, painted, traces, sky }
}

/// Shared meshes for the things in every area.
struct Props {
    bit: Mesh,
    capsule: Mesh,
    core: Mesh,
    bug_body: Mesh,
    bug_eye: Mesh,
    bug_leg: Mesh,
    balls: Vec<Mesh>,
    artifacts: Vec<Mesh>,
    pip: Model,
    car: Mesh,
    gold_ball: Mesh,
}

use crate::physics::COLORS as BALL_COLORS;

fn ball_mesh_index(c: [f32; 3]) -> usize {
    BALL_COLORS.iter().position(|b| *b == c).unwrap_or(5)
}

fn artifact_mesh(id: usize) -> Mesh {
    let white = rgba(0.92, 0.93, 0.96, 1.0);
    let dark = rgba(0.2, 0.21, 0.24, 1.0);
    let cyan = rgba(0.35, 0.9, 1.0, 1.0);
    let amber = rgba(1.0, 0.7, 0.25, 1.0);
    let mut m = Mesh::default();
    let t = mesh::TILE;
    match id {
        0 => {
            m.add(&mesh::cylinder(vec3(0.0, 0.7, 0.0), 0.18, 0.6, 6, amber, t, false, true));
            m.add(&mesh::cylinder(vec3(0.0, 0.9, 0.0), 0.12, 0.2, 6, rgba(1.0, 0.9, 0.6, 1.0), t, false, false));
        }
        1 => {
            m.add(&mesh::cuboid(vec3(0.0, 0.35, 0.0), 0.45, 0.25, 0.2, dark, t));
            m.add(&mesh::sphere(vec3(-0.3, 0.35, 0.08), 0.18, 8, 6, dark));
            m.add(&mesh::sphere(vec3(0.3, 0.35, 0.08), 0.18, 8, 6, dark));
            m.add(&mesh::cuboid(vec3(0.0, 0.37, -0.05), 0.15, 0.1, 0.02, rgba(0.5, 0.6, 0.5, 1.0), t));
        }
        2 => {
            m.add(&mesh::cylinder(vec3(0.0, 0.3, 0.0), 0.45, 0.03, 24, rgba(0.85, 0.85, 0.95, 1.0), t, false, true));
            m.add(&mesh::cylinder(vec3(0.0, 0.31, 0.0), 0.08, 0.04, 12, dark, t, false, false));
        }
        3 => {
            m.add(&mesh::cuboid(vec3(0.0, 0.4, 0.0), 0.35, 0.2, 0.15, rgba(0.6, 0.6, 0.65, 1.0), t));
            m.add(&mesh::cylinder(vec3(0.0, 0.25, 0.0), 0.06, 0.25, 8, rgba(1.0, 0.3, 0.3, 1.0), t, false, false));
        }
        4 => {
            m.add(&mesh::cuboid(vec3(0.0, 0.45, 0.0), 0.4, 0.3, 0.4, rgba(0.8, 0.3, 0.45, 1.0), t));
            m.add(&mesh::cuboid(vec3(0.0, 0.5, 0.0), 0.2, 0.15, 0.05, cyan, t));
        }
        5 => {
            m.add(&mesh::cuboid(vec3(0.0, 0.2, 0.0), 0.35, 0.2, 0.08, rgba(0.15, 0.4, 0.2, 1.0), t));
            m.add(&mesh::cuboid(vec3(0.0, 0.25, 0.0), 0.15, 0.1, 0.05, dark, t));
        }
        6 => {
            m.add(&mesh::cuboid(vec3(0.0, 0.4, 0.0), 0.35, 0.35, 0.3, white, t));
            m.add(&mesh::cylinder(vec3(0.25, 0.8, 0.0), 0.03, 0.4, 6, dark, t, false, false));
            m.add(&mesh::cuboid(vec3(0.0, 0.41, 0.3), 0.15, 0.05, 0.05, cyan, t));
        }
        _ => {
            m.add(&mesh::cuboid(vec3(0.0, 0.25, 0.0), 0.5, 0.35, 0.12, white, t));
            m.add(&mesh::cuboid(vec3(0.0, 0.26, 0.2), 0.3, 0.02, 0.03, cyan, t));
        }
    }
    m
}

impl Props {
    fn new() -> Props {
        let mut capsule = mesh::ellipsoid(Vec3::ZERO, vec3(0.32, 0.42, 0.32), 14, 10, rgba(1.0, 0.8, 0.35, 1.0));
        capsule.tint(rgba(1.0, 0.8, 0.35, 1.0));
        Props {
            bit: mesh::octahedron(0.2, 0.3, rgba(0.4, 1.0, 1.0, 1.0)),
            capsule,
            core: mesh::sphere(Vec3::ZERO, 0.7, 18, 12, rgba(1.0, 1.0, 1.0, 1.0)),
            bug_body: mesh::ellipsoid(Vec3::ZERO, vec3(0.42, 0.3, 0.5), 12, 8, rgba(0.85, 0.2, 0.5, 1.0)),
            bug_eye: mesh::sphere(Vec3::ZERO, 0.09, 6, 4, rgba(1.0, 0.95, 0.4, 1.0)),
            bug_leg: mesh::cuboid(Vec3::ZERO, 0.04, 0.04, 0.3, rgba(0.25, 0.1, 0.2, 1.0), mesh::TILE),
            balls: BALL_COLORS.iter().map(|c| mesh::sphere(Vec3::ZERO, 1.0, 12, 8, gfx::rgb3(*c))).collect(),
            artifacts: (0..8).map(artifact_mesh).collect(),
            pip: Model::new(),
            car: eggs::car_mesh(),
            gold_ball: mesh::sphere(Vec3::ZERO, 1.0, 14, 10, rgba(1.0, 0.75, 0.3, 1.0)),
        }
    }
}

// ------------------------------------------------------------ effects

struct Particle {
    pos: Vec3,
    vel: Vec3,
    life: f32,
    max: f32,
    color: [f32; 3],
    size: f32,
    gravity: f32,
}

fn burst(ps: &mut Vec<Particle>, at: Vec3, n: usize, color: [f32; 3], speed: f32, seed: f32) {
    for k in 0..n {
        let a = (k as f32 * 2.39996 + seed * 7.0).sin() * std::f32::consts::PI + k as f32 * 1.3;
        let up = 0.4 + ((k as f32 * 1.7 + seed).sin() * 0.5 + 0.5) * 0.8;
        let s = speed * (0.6 + 0.4 * ((k as f32 * 3.1 + seed * 2.0).cos() * 0.5 + 0.5));
        ps.push(Particle { pos: at, vel: vec3(a.cos() * s, up * s, a.sin() * s), life: 0.0, max: 0.6 + (k % 3) as f32 * 0.15, color, size: 0.35, gravity: 9.0 });
    }
}

// ------------------------------------------------------------ the area

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Title,
    Play,
    /// Fading out towards another area (target, spawn at its gate?).
    Leaving(f32, Zone),
    Arriving(f32),
    Cheer(f32),
    Ending(f32),
    /// At a loading point: the area's data is being found (see `Load`).
    Loading(Zone, Zone),
}

struct Area {
    level: Level,
    scene: Scene,
    balls: Vec<Ball>,
    pip: Pip,
    respawn: Vec3,
    respawn_facing: f32,
    cam_yaw: f32,
    cam_pitch: f32,
    cam_pos: Vec3,
    cam_look: Vec3,
    cam_manual: f32,
    time: f32,
    bits_here: u32,
    capsules_here: u8,
    particles: Vec<Particle>,
    /// When the bridge started appearing.
    bridge_t: Option<f32>,
    banner: Option<(String, f32)>,
    run: Option<(usize, f32)>,
    last_run: Option<(f32, bool)>,
    bowling_done: Option<f32>,
    fall_fade: f32,
}

fn new_area(zone: Zone, from_gate: Option<Zone>) -> Area {
    let mut level = levels::build(zone);
    let balls = std::mem::take(&mut level.balls);
    let (spawn, facing) = match from_gate {
        Some(z) if zone == Zone::Hub => {
            let g = levels::gate_pos(z);
            // just in front of the gate, facing the dock
            (g - g.normalize() * 2.5, (-g.x).atan2(-g.z))
        }
        _ => (level.spawn, std::f32::consts::PI),
    };
    let cam_yaw = (-facing.sin()).atan2(-facing.cos());
    let scene = build_scene(&level);
    let pip = Pip::new(spawn, facing);
    let look = spawn + vec3(0.0, 0.8, 0.0);
    let cam_pos = look + vec3(cam_yaw.sin() * 8.0, 3.5, cam_yaw.cos() * 8.0);
    Area {
        level,
        scene,
        balls,
        pip,
        respawn: spawn,
        respawn_facing: facing,
        cam_yaw,
        cam_pitch: 0.38,
        cam_pos,
        cam_look: look,
        cam_manual: 0.0,
        time: 0.0,
        bits_here: 0,
        capsules_here: 0,
        particles: Vec::new(),
        bridge_t: None,
        banner: Some((zone.name().to_string(), 2.5)),
        run: None,
        last_run: None,
        bowling_done: None,
        fall_fade: 0.0,
    }
}

fn wrap(mut a: f32) -> f32 {
    while a > std::f32::consts::PI {
        a -= std::f32::consts::TAU;
    }
    while a < -std::f32::consts::PI {
        a += std::f32::consts::TAU;
    }
    a
}

/// Projects a world point to the screen (None when behind the camera).
fn project(vp: &Mat4, p: Vec3) -> Option<(f32, f32)> {
    let m = &vp.0;
    let x = m[0][0] * p.x + m[0][1] * p.y + m[0][2] * p.z + m[0][3];
    let y = m[1][0] * p.x + m[1][1] * p.y + m[1][2] * p.z + m[1][3];
    let w = m[3][0] * p.x + m[3][1] * p.y + m[3][2] * p.z + m[3][3];
    if w < 0.1 {
        return None;
    }
    Some(((x / w * 0.5 + 0.5) * 640.0, (0.5 - y / w * 0.5) * 480.0))
}

pub struct Game {
    g: Gfx,
    tex: Tex,
    fonts: Fonts,
    props: Props,
    audio: Audio,
    lcd: PadScreen,
    save: Progress,
    area: Area,
    phase: Phase,
    prev: Pad,
    pause: Option<usize>,
    title_t: f32,
    /// A loading point in progress (between areas).
    load: Load,
    bay_seen: u32,
    bay: Bay,
    /// A music CD is playing in place of the game's music.
    cd_on: bool,
    cd_track: u32,
    /// Songs copied to flash (by zone index).
    flash: u8,
    eggs: Eggs,
}

/// Getting an area's data into RAM at a loading point.
enum Load {
    Idle,
    /// Ready to look for it: RAM, then flash, then the disc.
    Start,
    Reading(DmaBuf, f32),
    /// Waiting for the PIP disc to go back in.
    Insert(f32),
}

/// Easter eggs and silly things (see `eggs`).
#[derive(Default)]
pub struct Eggs {
    pub code: Vec<u32>,
    pub idle: f32,
    pub dock_spin: f32,
    pub dock_prev: Option<f32>,
    pub dock_done: bool,
    pub falls: u32,
    pub car_gone: Option<f32>,
    pub golden_home: bool,
    pub gold: bool,
    pub season_shown: bool,
    /// The developers' warp, left in: hold SELECT on the title, L1/R1.
    pub warp: Option<Zone>,
    /// R3: the camera goes up high to show the way.
    pub birdseye: bool,
}

/// Whether the game's files can be read right now: always when installed,
/// otherwise only with its disc in Bay A.
fn can_read() -> bool {
    tandem::source() != tandem::lumen::source::DISC || disc::bay() == Bay::Game
}

/// A song's name in flash.
fn flash_name(path: &str) -> String {
    format!("song-{}", path.trim_start_matches("SND/").trim_end_matches(".ADP"))
}

const SONG_ZONES: [Zone; 5] = [Zone::Hub, Zone::Clock, Zone::Disc, Zone::Forge, Zone::Pad];

/// Which songs are in flash.
fn flash_mask() -> u8 {
    let mut m = 0;
    for z in SONG_ZONES {
        if tandem::save::read(&flash_name(z.song())).is_some_and(|b| b.len() > 1024) {
            m |= 1 << z.index();
        }
    }
    m
}

fn bay_text(b: Bay) -> &'static str {
    match b {
        Bay::Empty => "BAY A IS EMPTY",
        Bay::Open => "THE TRAY IS OPEN",
        Bay::Reading => "READING THE DISC...",
        Bay::Game => "PIP DISC FOUND",
        Bay::Audio => "THAT'S A MUSIC CD: SWAP IN THE PIP DISC",
        Bay::Other => "THAT'S A DIFFERENT DISC",
    }
}

pub fn run() {
    tandem::log("PIP booting");
    let mut g = Gfx::new();
    let (tex, fonts) = load(&mut g);
    let mut audio = Audio::new(|n| load_file(&mut g, n, 1.0));
    let flash = flash_mask();
    let hub = Zone::Hub.song();
    let bytes = if flash & (1 << Zone::Hub.index()) != 0 { tandem::save::read(&flash_name(hub)) } else { None };
    let bytes = bytes.unwrap_or_else(|| load_file(&mut g, hub, 1.0));
    audio.insert(hub, &bytes);
    let mut game = Game {
        g,
        tex,
        fonts,
        props: Props::new(),
        audio,
        lcd: PadScreen::new(),
        save: Progress::load(),
        area: new_area(Zone::Hub, None),
        phase: Phase::Title,
        prev: Pad::default(),
        pause: None,
        title_t: 0.0,
        load: Load::Idle,
        bay_seen: disc::bay_changes(),
        bay: disc::bay(),
        cd_on: false,
        cd_track: 0,
        flash,
        eggs: Eggs::default(),
    };
    game.audio.song(Zone::Hub.song());
    game.on_arrive();
    loop {
        let pad = Pad::read();
        game.update(&pad, 1.0 / 60.0);
        game.prev = pad;
        game.draw();
        tandem::vsync();
    }
}

const PAUSE_ITEMS: [&str; 4] = ["RESUME", "BACK TO THE MAINBOARD", "RESTART AT CHECKPOINT", "COPY MUSIC TO FLASH"];

impl Game {
    fn update(&mut self, pad: &Pad, dt: f32) {
        let prev = self.prev.clone();
        let pressed = |b| pad.pressed(&prev, b);
        self.audio.update(dt);
        self.watch_bay(pad, &prev);
        match self.phase {
            Phase::Title => {
                self.title_t += dt;
                self.area.time += dt;
                self.step_world(dt);
                self.title_code(pad, &prev);
                if pressed(buttons::START) || pressed(buttons::I) {
                    self.audio.play(Fx::Select);
                    match self.eggs.warp {
                        Some(z) if z != Zone::Hub => self.phase = Phase::Leaving(0.0, z),
                        _ => {
                            self.phase = Phase::Play;
                            self.area.banner = Some((Zone::Hub.name().into(), 2.5));
                        }
                    }
                }
                return;
            }
            Phase::Leaving(t, to) => {
                let t = t + dt;
                self.step_world(dt);
                if t >= 0.6 {
                    self.phase = Phase::Loading(to, self.area.level.zone);
                    self.load = Load::Start;
                } else {
                    self.phase = Phase::Leaving(t, to);
                }
                return;
            }
            Phase::Loading(to, from) => {
                self.loading(to, from, &prev, pad, dt);
                return;
            }
            Phase::Arriving(t) => {
                self.phase = if t + dt >= 0.6 { Phase::Play } else { Phase::Arriving(t + dt) };
            }
            Phase::Cheer(t) => {
                let t = t + dt;
                self.area.pip.cheer = 1.0;
                self.area.pip.vel = Vec3::ZERO;
                self.step_world(dt);
                self.cheer_camera(dt);
                if t > 4.5 {
                    self.audio.play(Fx::Warp);
                    self.phase = Phase::Leaving(0.0, Zone::Hub);
                } else {
                    self.phase = Phase::Cheer(t);
                }
                return;
            }
            Phase::Ending(t) => {
                let t = t + dt;
                self.area.pip.cheer = 1.0;
                self.step_world(dt);
                self.cheer_camera(dt);
                if t > 12.0 && (pressed(buttons::I) || pressed(buttons::START)) {
                    self.phase = Phase::Play;
                } else {
                    self.phase = Phase::Ending(t);
                }
                return;
            }
            Phase::Play => {}
        }
        // pause
        if let Some(sel) = self.pause {
            if pressed(buttons::UP) && sel > 0 {
                self.pause = Some(sel - 1);
                self.audio.play(Fx::Beep);
            } else if pressed(buttons::DOWN) && sel + 1 < PAUSE_ITEMS.len() {
                self.pause = Some(sel + 1);
                self.audio.play(Fx::Beep);
            } else if pressed(buttons::START) || pressed(buttons::II) {
                self.pause = None;
            } else if pressed(buttons::I) {
                self.audio.play(Fx::Select);
                self.pause = None;
                match sel {
                    1 => {
                        self.audio.play(Fx::Warp);
                        self.phase = Phase::Leaving(0.0, Zone::Hub);
                    }
                    2 => {
                        let a = &mut self.area;
                        a.pip.respawn(a.respawn, a.respawn_facing);
                    }
                    3 => self.copy_to_flash(),
                    _ => {}
                }
            }
            self.audio.music_volume(0.35);
            self.audio.hover(0.0);
            return;
        }
        if pressed(buttons::START) && self.phase == Phase::Play {
            self.pause = Some(0);
            self.audio.play(Fx::Beep);
            return;
        }
        self.audio.music_volume(0.8);
        self.play(pad, dt);
    }

    /// A loading point: the area's music from RAM, flash or the disc. Only
    /// the disc needs the disc, so with everything cached a music CD can
    /// stay in Bay A for the whole game.
    fn loading(&mut self, to: Zone, from: Zone, prev: &Pad, pad: &Pad, dt: f32) {
        let path = to.song();
        let mut done = false;
        match &mut self.load {
            Load::Idle | Load::Start => {
                if self.audio.has(path) {
                    done = true;
                } else if self.flash & (1 << to.index()) != 0 {
                    match tandem::save::read(&flash_name(path)) {
                        Some(b) => {
                            self.audio.insert(path, &b);
                            done = true;
                        }
                        None => self.flash &= !(1 << to.index()),
                    }
                } else if can_read() {
                    self.load = match disc::open(path) {
                        Some(f) => {
                            let mut buf = DmaBuf::new(f.size as usize);
                            if disc::read(2, f, 0, f.size, buf.as_ptr(), false) {
                                Load::Reading(buf, 0.0)
                            } else {
                                Load::Insert(0.0)
                            }
                        }
                        None => Load::Insert(0.0),
                    };
                } else {
                    self.load = Load::Insert(0.0);
                }
            }
            Load::Reading(buf, t) => {
                *t += dt;
                match disc::status(2) {
                    Status::Busy => {}
                    Status::Done(_) => {
                        let b = buf.bytes().to_vec();
                        self.audio.insert(path, &b);
                        done = true;
                    }
                    // the disc came out mid-read
                    _ => self.load = Load::Insert(0.0),
                }
            }
            Load::Insert(t) => {
                *t += dt;
                if can_read() && *t > 0.3 {
                    self.load = Load::Start;
                } else if pad.pressed(prev, buttons::II) {
                    // give up: back where we were
                    self.audio.play(Fx::Beep);
                    self.load = Load::Idle;
                    self.phase = Phase::Arriving(0.0);
                    self.area.banner = Some(("THE ZONE NEEDS THE PIP DISC".into(), 2.5));
                    return;
                }
            }
        }
        if done {
            self.load = Load::Idle;
            self.area = new_area(to, if to == Zone::Hub { Some(from) } else { None });
            self.audio.song(to.song());
            self.phase = Phase::Arriving(0.0);
            self.on_arrive();
        }
    }

    /// Bay A changed (a disc in or out), and the music CD's controls.
    fn watch_bay(&mut self, pad: &Pad, prev: &Pad) {
        let n = disc::bay_changes();
        if n != self.bay_seen {
            self.bay_seen = n;
            let was = self.bay;
            self.bay = disc::bay();
            let a = &mut self.area;
            match self.bay {
                Bay::Audio if cd::tracks() > 0 => {
                    self.cd_track = 0;
                    self.cd_on = true;
                    cd::volume(0.9);
                    cd::play(0);
                    self.audio.duck(true);
                    if a.level.zone == Zone::Disc {
                        a.banner = Some(("HEY! THAT'S NOT OUR DISC!".into(), 3.0));
                        a.pip.set_face(Face::Ouch, 2.0);
                    } else {
                        a.banner = Some((format!("MUSIC CD: {} TRACKS  (L2 R2 SKIP, SELECT SWAPS)", cd::tracks()), 4.0));
                    }
                }
                Bay::Game if was != Bay::Game && self.phase != Phase::Title => {
                    a.banner = Some(("THE PIP DISC IS BACK".into(), 2.0));
                }
                Bay::Open if self.cd_on || was == Bay::Game => {
                    a.banner = Some(("BAY A OPEN".into(), 1.5));
                }
                _ => {}
            }
            if self.bay != Bay::Audio && self.cd_on {
                self.cd_on = false;
                self.audio.duck(false);
            }
        }
        if self.bay == Bay::Audio && cd::tracks() > 0 && self.pause.is_none() {
            let n = cd::tracks();
            if pad.pressed(prev, buttons::SELECT) {
                self.cd_on = !self.cd_on;
                self.audio.duck(self.cd_on);
                if self.cd_on {
                    cd::play(self.cd_track);
                    self.area.banner = Some((format!("CD TRACK {}", self.cd_track + 1), 1.5));
                } else {
                    cd::stop();
                    self.area.banner = Some(("GAME MUSIC".into(), 1.5));
                }
            }
            if self.cd_on {
                if let Some((t, _)) = cd::position() {
                    self.cd_track = t;
                }
                let step = if pad.pressed(prev, buttons::R2) { 1 } else if pad.pressed(prev, buttons::L2) { n - 1 } else { 0 };
                if step != 0 {
                    self.cd_track = (self.cd_track + step) % n;
                    cd::play(self.cd_track);
                    self.area.banner = Some((format!("CD TRACK {}", self.cd_track + 1), 1.5));
                }
            }
        }
    }

    /// Copies every song to the console's flash so the game never needs the
    /// disc for music again (2.9 MB).
    fn copy_to_flash(&mut self) {
        let mut missing = 0;
        let mut full = false;
        for (k, z) in SONG_ZONES.iter().enumerate() {
            let bit = 1 << z.index();
            if self.flash & bit != 0 {
                continue;
            }
            let path = z.song();
            if !self.audio.has(path) {
                if !can_read() {
                    missing += 1;
                    continue;
                }
                let (g, f) = (&mut self.g, &self.fonts);
                match disc::load(path, || copy_frame(g, f, k)) {
                    Some(b) => self.audio.insert(path, &b),
                    None => {
                        missing += 1;
                        continue;
                    }
                }
            }
            copy_frame(&mut self.g, &self.fonts, k);
            let bytes = self.audio.song_bytes(path).map(|b| b.to_vec()).unwrap_or_default();
            match tandem::save::write(&flash_name(path), &bytes) {
                Ok(()) => self.flash |= bit,
                Err(tandem::save::Error::Full) => {
                    full = true;
                    break;
                }
                Err(_) => missing += 1,
            }
        }
        let msg = if full {
            "THE CONSOLE'S FLASH IS FULL".to_string()
        } else if missing > 0 {
            format!("{} SONGS NEED THE PIP DISC IN BAY A", missing)
        } else {
            "ALL MUSIC IN FLASH: THE DISC CAN COME OUT".to_string()
        };
        self.audio.play(if missing == 0 && !full { Fx::Chime } else { Fx::Thunk });
        self.area.banner = Some((msg, 3.5));
    }

    /// Moves everything but Pip's controls (title, cutscenes).
    fn step_world(&mut self, dt: f32) {
        let a = &mut self.area;
        a.time += dt;
        let beat = self.audio.beats(a.level.zone.bars());
        a.level.animate(a.time, beat, dt);
        let _ = a.pip.step(&mut a.level, Input::default(), 0.0, dt);
        physics::step(&mut a.level, &mut a.balls, &mut a.pip, dt);
        update_particles(&mut a.particles, dt);
        self.orbit_camera(dt);
    }

    fn orbit_camera(&mut self, dt: f32) {
        let a = &mut self.area;
        if self.phase == Phase::Title {
            a.cam_yaw += dt * 0.12;
            let look = vec3(0.0, 1.5, 0.0);
            let pos = look + vec3(a.cam_yaw.sin() * 22.0, 9.0, a.cam_yaw.cos() * 22.0);
            a.cam_pos = pos;
            a.cam_look = look;
        }
    }

    fn cheer_camera(&mut self, dt: f32) {
        let a = &mut self.area;
        let c = a.pip.pos + vec3(0.0, 0.6, 0.0);
        let f = a.pip.facing;
        let target = c + vec3(f.sin() * 4.0, 1.4, f.cos() * 4.0);
        let k = (dt * 3.0).min(1.0);
        a.cam_pos = a.cam_pos.lerp(target, k);
        a.cam_look = a.cam_look.lerp(c, k);
    }

    fn play(&mut self, pad: &Pad, dt: f32) {
        let prev = self.prev.clone();
        let pressed = |b| pad.pressed(&prev, b);
        self.eggs(pad, &prev, dt);
        let a = &mut self.area;
        a.time += dt;
        let beat = self.audio.beats(a.level.zone.bars());
        a.level.animate(a.time, beat, dt);

        // camera turning
        let mut turn = pad.rx;
        if pad.held(buttons::L1) {
            turn -= 1.0;
        }
        if pad.held(buttons::R1) {
            turn += 1.0;
        }
        if turn.abs() > 0.15 {
            a.cam_yaw += turn * 2.4 * dt;
            a.cam_manual = 1.2;
        } else {
            a.cam_manual = (a.cam_manual - dt).max(0.0);
        }
        if pad.ry.abs() > 0.2 {
            a.cam_pitch = (a.cam_pitch + pad.ry * 1.2 * dt).clamp(0.12, 1.1);
        }
        // the stick, relative to the camera
        let (sy, cy) = a.cam_yaw.sin_cos();
        let (lx, ly) = (pad.lx, pad.ly);
        let len = (lx * lx + ly * ly).sqrt();
        let (lx, ly) = if len > 1.0 { (lx / len, ly / len) } else if len < 0.15 { (0.0, 0.0) } else { (lx, ly) };
        let mx = cy * lx - sy * (-ly);
        let mz = -sy * lx - cy * (-ly);

        // near a gate (hub): I enters instead of jumping
        let mut gate = None;
        for g in &a.level.gates {
            let d = a.pip.pos - g.pos;
            if d.x * d.x + d.z * d.z < 3.0 * 3.0 {
                gate = Some(g.zone);
            }
        }
        if let (Some(z), true) = (gate, pressed(buttons::I)) {
            self.audio.play(Fx::Warp);
            self.phase = Phase::Leaving(0.0, z);
            return;
        }
        // reading areas slow the marble
        let mut limit = a.level.max_speed;
        let p = a.pip.pos;
        let near = |c: Vec3, r: f32| {
            let d = p - c;
            d.x * d.x + d.z * d.z < r * r
        };
        if a.level.hints.iter().any(|h| near(h.pos, h.radius)) || a.level.slow.iter().any(|s| near(s.0, s.1)) || a.level.gates.iter().any(|g| near(g.pos, 3.5)) {
            limit = player::SLOW_SPEED;
        }
        let inp = Input { mx, mz, jump: pressed(buttons::I), jump_held: pad.held(buttons::I), dash: pressed(buttons::II) || pressed(buttons::III) };
        let ev = a.pip.step(&mut a.level, inp, limit, dt);
        if ev.jumped {
            self.audio.play(Fx::Jump);
        }
        if ev.landed {
            self.audio.play(Fx::Land);
        }
        if ev.dashed {
            self.audio.play(Fx::Spin);
        }
        if ev.bounced {
            self.audio.play(Fx::Boing);
            a.pip.set_face(Face::Happy, 0.6);
        }
        if ev.boosted {
            self.audio.play_pitched(Fx::Warp, 1.6);
            a.pip.set_face(Face::Happy, 0.8);
            let at = a.pip.pos + vec3(0.0, 0.3, 0.0);
            burst(&mut a.particles, at, 10, [0.4, 0.9, 1.0], 4.0, a.time);
        }
        if ev.bumped > 9.0 {
            self.audio.play(Fx::Thunk);
            a.pip.set_face(Face::Ouch, 0.4);
        }
        self.audio.hover(if ev.hovering { 1.0 } else { 0.0 });

        // marbles
        let hits = physics::step(&mut a.level, &mut a.balls, &mut a.pip, dt);
        if hits.hardest > 3.0 {
            let d = (hits.at - a.pip.pos).length();
            let vol = (hits.hardest / 12.0).min(1.0) * (1.0 - d / 30.0).max(0.0);
            if vol > 0.05 {
                self.audio.play_pitched(Fx::Land, 1.3 + (hits.hardest * 0.05).min(0.6));
            }
        }
        update_particles(&mut a.particles, dt);

        // bits
        let centre = a.pip.pos + vec3(0.0, player::RADIUS, 0.0);
        for b in &mut a.level.bits {
            if b.taken {
                b.t += dt;
                continue;
            }
            if (b.pos - centre).length() < 0.95 {
                b.taken = true;
                a.bits_here += 1;
                self.save.bits += 1;
                self.audio.bit();
                burst(&mut a.particles, b.pos, 6, [0.4, 1.0, 1.0], 3.0, b.pos.x);
            }
        }
        // capsules
        for c in &mut a.level.capsules {
            if c.2 || (c.1 - centre).length() > 1.1 {
                continue;
            }
            c.2 = true;
            let had = self.save.capsules & (1 << c.0) != 0;
            self.save.capsules |= 1 << c.0;
            a.capsules_here |= 1 << c.0;
            self.save.save();
            self.audio.play(Fx::Chime);
            a.pip.set_face(Face::Happy, 1.5);
            burst(&mut a.particles, c.1, 24, [1.0, 0.8, 0.35], 5.0, c.1.z);
            a.banner = Some((format!("{}{}", if had { "AGAIN: " } else { "CAPSULE: " }, ARTIFACTS[c.0 as usize]), 3.0));
        }
        // the core
        if let Some(cp) = a.level.core {
            if !a.level.core_taken && (cp - centre).length() < 1.3 {
                a.level.core_taken = true;
                self.save.cores |= 1 << a.level.zone.index();
                self.save.save();
                self.audio.play(Fx::Fanfare);
                self.audio.music_volume(0.0);
                a.pip.set_face(Face::Happy, 5.0);
                burst(&mut a.particles, cp, 40, a.level.zone.color(), 7.0, 1.0);
                self.phase = Phase::Cheer(0.0);
                return;
            }
        }
        // checkpoints
        for &c in &a.level.checkpoints {
            let d = a.pip.pos - c;
            if d.x * d.x + d.z * d.z < 2.0 * 2.0 && d.y.abs() < 1.5 && (a.respawn - c).length() > 0.5 {
                a.respawn = c;
                a.respawn_facing = a.pip.facing;
                self.audio.play(Fx::Select);
                burst(&mut a.particles, c + vec3(0.0, 0.3, 0.0), 12, [0.4, 1.0, 0.6], 3.0, c.z);
            }
        }
        // bugs
        let mut bugs = std::mem::take(&mut a.level.bugs);
        for bug in &mut bugs {
            bug.t += dt;
            if !bug.alive {
                continue;
            }
            let span = bug.b - bug.a;
            let len = span.length().max(0.1);
            let mut k = (bug.pos - bug.a).dot(span) / (len * len) + bug.dir * bug.speed * dt / len;
            if k >= 1.0 || k <= 0.0 {
                bug.dir = -bug.dir;
                k = k.clamp(0.0, 1.0);
            }
            bug.pos = bug.a.lerp(bug.b, k);
            if let Some((_, top)) = a.level.ground(bug.pos + vec3(0.0, 0.5, 0.0), bug.pos.y + 1.0) {
                bug.pos.y = top;
            }
            // marbles bowl them over
            let mut popped = a.balls.iter().any(|b| (b.pos - (bug.pos + vec3(0.0, 0.3, 0.0))).length() < b.r + 0.45 && b.vel.length() > 4.0);
            let d = centre - (bug.pos + vec3(0.0, 0.3, 0.0));
            if !popped && d.length() < player::RADIUS + 0.45 {
                let stomp = a.pip.vel.y < -1.0 && a.pip.pos.y > bug.pos.y + 0.25;
                if a.pip.charging() || stomp {
                    popped = true;
                    if stomp {
                        a.pip.vel.y = 9.0;
                        a.pip.ground = None;
                    }
                } else if a.pip.hurt(bug.pos) {
                    self.audio.play(Fx::Hurt);
                }
            }
            if popped {
                bug.alive = false;
                bug.t = 0.0;
                self.audio.play(Fx::Pop);
                burst(&mut a.particles, bug.pos + vec3(0.0, 0.3, 0.0), 16, [1.0, 0.3, 0.6], 5.0, bug.pos.x);
                // they drop bits
                for k in 0..3 {
                    let an = k as f32 * 2.1;
                    a.level.bits.push(crate::world::Bit { pos: bug.pos + vec3(an.cos() * 0.9, 0.6, an.sin() * 0.9), on: None, taken: false, t: 0.0 });
                }
            }
        }
        a.level.bugs = bugs;
        // the laser sleds
        let mut buzz: f32 = 0.0;
        for h in &a.level.hazards {
            let d = vec3(a.pip.pos.x - h.pos.x, 0.0, a.pip.pos.z - h.pos.z).length();
            buzz = buzz.max((1.0 - d / 14.0).max(0.0));
            if d < h.r + player::RADIUS * 0.8 && a.pip.pos.y < h.pos.y + h.h && a.pip.hurt(h.pos) {
                self.audio.play(Fx::Hurt);
            }
        }
        self.audio.laser(buzz);
        // the paint floor
        if !a.level.paint.is_empty() && !a.level.painted && a.level.paint.iter().all(|p| *p) {
            a.level.painted = true;
            a.bridge_t = Some(a.time);
            self.audio.play(Fx::Chime);
            a.pip.set_face(Face::Happy, 2.0);
            a.banner = Some(("PICTURE COMPLETE: BRIDGE RASTERIZED".into(), 3.0));
        }
        // marble runs: start and finish gates
        for (k, (s, f)) in a.level.runs.iter().enumerate() {
            let at = |q: Vec3| (a.pip.pos - q).length() < 2.4;
            if at(*s) {
                if a.run.is_none() {
                    self.audio.play(Fx::Beep);
                }
                a.run = Some((k, a.time));
            }
            if let Some((rk, t0)) = a.run {
                if rk == k && at(*f) {
                    let t = a.time - t0;
                    let slot = if a.level.zone == Zone::Hub { 4 } else { a.level.zone.index() };
                    let best = self.save.best_run[slot];
                    let record = best <= 0.0 || t < best;
                    if record {
                        self.save.best_run[slot] = t;
                        self.save.save();
                    }
                    a.last_run = Some((t, record));
                    a.run = None;
                    self.audio.play(Fx::Chime);
                    a.pip.set_face(Face::Happy, 1.5);
                }
            }
        }
        // bowling (hub): all ten pins down
        if a.level.zone == Zone::Hub && a.bowling_done.is_none() {
            let pins: Vec<&Ball> = a.balls.iter().filter(|b| b.pin).collect();
            if !pins.is_empty() && pins.iter().all(|b| b.knocked()) {
                a.bowling_done = Some(a.time);
                self.save.bowled += 1;
                self.save.save();
                self.audio.play(Fx::Fanfare);
                a.pip.set_face(Face::Happy, 2.0);
                a.banner = Some(("STRIKE! ALL TEN PINS".into(), 3.0));
                for k in 0..5 {
                    let an = k as f32 * 1.25;
                    let c = a.pip.pos + vec3(an.cos() * 1.5, 0.8, an.sin() * 1.5);
                    a.level.bits.push(crate::world::Bit { pos: c, on: None, taken: false, t: 0.0 });
                }
            }
        }
        if let Some(t) = a.bowling_done {
            if a.time - t > 6.0 {
                for b in a.balls.iter_mut().filter(|b| b.pin) {
                    *b = { let mut n = Ball::new(b.home, b.r, b.color); n.pin = true; n };
                }
                a.bowling_done = None;
            }
        }
        // the end: all four cores, back at the dock
        if a.level.zone == Zone::Hub && self.save.cores & 15 == 15 && (a.pip.pos - vec3(0.0, 0.6, 0.0)).length() < 2.6 && self.phase == Phase::Play {
            if a.banner.as_ref().is_none_or(|b| !b.0.starts_with("SYSTEM")) {
                self.audio.play(Fx::Fanfare);
                burst(&mut a.particles, vec3(0.0, 1.5, 0.0), 60, [0.4, 1.0, 0.8], 9.0, 3.0);
                a.banner = Some(("SYSTEM BOOT COMPLETE".into(), 5.0));
                self.phase = Phase::Ending(0.0);
                return;
            }
        }
        // falling off, or out of battery
        let fell = a.pip.pos.y < a.level.kill_y;
        if fell || a.pip.health == 0 {
            a.fall_fade = 1.0;
            a.pip.respawn(a.respawn, a.respawn_facing);
            a.cam_yaw = (-a.respawn_facing.sin()).atan2(-a.respawn_facing.cos());
            a.run = None;
            self.audio.play(Fx::Boing);
        }
        a.fall_fade = (a.fall_fade - dt * 1.5).max(0.0);
        if let Some((_, t)) = &mut a.banner {
            *t -= dt;
            if *t <= 0.0 {
                a.banner = None;
            }
        }
        self.follow_camera(dt);
        if fell {
            self.fell();
        }
    }

    fn follow_camera(&mut self, dt: f32) {
        let a = &mut self.area;
        let sp = a.pip.speed();
        if self.eggs.birdseye {
            let (s, c) = a.cam_yaw.sin_cos();
            // the right stick's pitch zooms out
            let h = 18.0 + 70.0 * (a.cam_pitch - 0.12);
            let look = a.pip.pos - vec3(s, 0.0, c) * (h * 0.6);
            let target = a.pip.pos + vec3(s * h * 0.25, h, c * h * 0.25);
            let k = (dt * 3.0).min(1.0);
            a.cam_pos = a.cam_pos.lerp(target, k);
            a.cam_look = a.cam_look.lerp(look, k);
            return;
        }
        // swing in behind the marble when it's going somewhere
        if a.cam_manual <= 0.0 && sp > 2.5 {
            let behind = (-a.pip.vel.x).atan2(-a.pip.vel.z);
            let d = wrap(behind - a.cam_yaw);
            let rate = 0.6 + (sp / 12.0).min(1.5);
            a.cam_yaw += d * (dt * rate).min(1.0);
        }
        let dist = 7.5 + (sp * 0.18).min(4.0);
        let look = a.pip.pos + vec3(0.0, 0.9, 0.0);
        let (s, c) = a.cam_yaw.sin_cos();
        let (ps, pc) = a.cam_pitch.sin_cos();
        let target = look + vec3(s * pc * dist, ps * dist, c * pc * dist);
        let k = (dt * 6.0).min(1.0);
        a.cam_pos = a.cam_pos.lerp(target, k);
        a.cam_look = a.cam_look.lerp(look, (dt * 10.0).min(1.0));
    }

    // -------------------------------------------------------- drawing

    fn draw(&mut self) {
        let a = &self.area;
        let view = Mat4::look_at(a.cam_pos, a.cam_look, Vec3::UP);
        let proj = Mat4::perspective(1.05, 4.0 / 3.0, 0.15, 320.0);
        let g = &mut self.g;
        g.begin();
        let fog = a.level.light.fog;
        g.b().clear_target(cmd::CLEAR_COLOR | cmd::CLEAR_DEPTH, tandem::gpu::rgb((fog[0] * 255.0) as u8, (fog[1] * 255.0) as u8, (fog[2] * 255.0) as u8), 1.0);
        let mut light = a.level.light;
        if self.eggs.birdseye {
            light.fog_start += 60.0;
            light.fog_end += 90.0;
        }
        g.set_camera(view, proj, light);
        // sky
        g.pass(Pass::Sky);
        g.model(&Mat4::translate(a.cam_pos));
        g.mesh(&a.scene.sky);
        // statics
        g.pass(Pass::Lit);
        g.model(&Mat4::IDENTITY);
        for (mi, m) in &a.scene.statics {
            g.tex(0, &self.tex.mats[*mi], false);
            g.mesh(m);
        }
        // moving solids
        for (i, s) in a.level.solids.iter().enumerate() {
            let Some(m) = &a.scene.dynamic[i] else { continue };
            if s.kind == Kind::Ghost {
                continue;
            }
            let mut mm = s.matrix();
            if let Kind::Bridge(k) = s.kind {
                let Some(t0) = a.bridge_t else { continue };
                let t = ((a.time - t0) * 3.0 - k as f32 * 0.6).clamp(0.0, 1.0);
                if t <= 0.0 {
                    continue;
                }
                mm = mm * Mat4::scale(vec3(t, t, t));
            }
            let mesh = match s.kind {
                Kind::Paint(p) if a.level.paint.get(p as usize) == Some(&true) => a.scene.painted[i].as_ref().unwrap_or(m),
                _ => m,
            };
            g.tex(0, &self.tex.mats[s.mat.index()], false);
            g.model(&mm);
            g.mesh(mesh);
        }
        let props = &self.props;
        let tex = &self.tex;
        // the archive's collected artifacts
        if a.level.zone == Zone::Hub {
            g.tex(0, &tex.mats[Mat::Panel.index()], false);
            for i in 0..8 {
                if self.save.capsules & (1 << i) != 0 {
                    let p = levels::pedestal(i);
                    g.model(&(Mat4::translate(p + vec3(0.0, 0.15 + (a.time * 1.5 + i as f32).sin() * 0.05, 0.0)) * Mat4::rotate_y(a.time * 0.6 + i as f32)));
                    g.mesh(&props.artifacts[i]);
                }
            }
        }
        // bugs
        for bug in &a.level.bugs {
            if !bug.alive {
                continue;
            }
            let facing = if bug.dir > 0.0 { (bug.b - bug.a).x.atan2((bug.b - bug.a).z) } else { (bug.a - bug.b).x.atan2((bug.a - bug.b).z) };
            let bob = (bug.t * 12.0 + bug.phase * 6.0).sin().abs() * 0.06;
            let root = Mat4::translate(bug.pos + vec3(0.0, 0.38 + bob, 0.0)) * Mat4::rotate_y(facing);
            g.tex(0, &tex.mats[Mat::Panel.index()], false);
            g.model(&root);
            g.mesh(&props.bug_body);
            for side in [-1.0f32, 1.0] {
                for k in 0..3 {
                    let sw = (bug.t * 14.0 + k as f32 * 2.0 + side).sin() * 0.25;
                    let leg = root * Mat4::translate(vec3(side * 0.42, -0.02, -0.25 + k as f32 * 0.25)) * Mat4::rotate_z(side * 0.9) * Mat4::rotate_x(sw);
                    g.model(&leg);
                    g.mesh(&props.bug_leg);
                }
            }
        }
        // marbles
        for b in a.balls.iter().filter(|b| !b.golden) {
            g.tex(0, &tex.mats[Mat::Panel.index()], false);
            g.model(&(Mat4::translate(b.pos) * Mat4::scale(vec3(b.r, b.r, b.r)) * b.roll));
            g.mesh(&props.balls[ball_mesh_index(b.color)]);
        }
        // Pip
        let pose = player::pose(&a.pip);
        player::draw(g, &props.pip, &pose, &a.pip, tex);
        // chrome: capsules and cores
        g.pass(Pass::Chrome);
        g.tex(0, &tex.metal, false);
        g.tex(1, &tex.env, true);
        g.reflect(0.7);
        for c in &a.level.capsules {
            if c.2 {
                continue;
            }
            g.model(&(Mat4::translate(c.1 + vec3(0.0, (a.time * 2.0).sin() * 0.12, 0.0)) * Mat4::rotate_y(a.time * 1.5)));
            g.mesh(&props.capsule);
        }
        if let (Some(cp), false) = (a.level.core, a.level.core_taken) {
            g.model(&(Mat4::translate(cp + vec3(0.0, (a.time * 1.6).sin() * 0.15, 0.0)) * Mat4::rotate_y(a.time)));
            g.mesh(&props.core);
        }
        for b in a.balls.iter().filter(|b| b.golden) {
            g.model(&(Mat4::translate(b.pos) * Mat4::scale(vec3(b.r, b.r, b.r)) * b.roll));
            g.mesh(&props.gold_ball);
        }
        if a.level.zone == Zone::Hub {
            eggs::draw_car(g, &props.car, a.time, self.eggs.car_gone);
        }
        // the hub's chrome orb sockets: cores brought home
        if a.level.zone == Zone::Hub {
            for (k, z) in Zone::ALL.iter().enumerate() {
                if self.save.cores & (1 << k) != 0 {
                    let d = levels::gate_pos(*z).normalize();
                    g.model(&(Mat4::translate(d * 1.5 + vec3(0.0, 1.2 + (a.time * 2.0 + k as f32).sin() * 0.1, 0.0)) * Mat4::scale(vec3(0.45, 0.45, 0.45))));
                    g.mesh(&props.core);
                }
            }
        }
        // the forge's big chrome orb
        for d in &a.level.deco {
            if let Deco::Beam { pos, h, .. } = d {
                if *h == 0.0 {
                    g.model(&(Mat4::translate(*pos + vec3(0.0, (a.time * 0.8).sin() * 0.4, 0.0)) * Mat4::scale(vec3(4.0, 4.0, 4.0)) * Mat4::rotate_y(a.time * 0.2)));
                    g.mesh(&props.core);
                }
            }
        }

        // bits (glowing, unlit)
        g.pass(Pass::Unlit);
        g.tex(0, &tex.glow, true);
        for b in &a.level.bits {
            if b.taken {
                continue;
            }
            g.model(&(Mat4::translate(b.pos + vec3(0.0, (a.time * 3.0 + b.pos.x).sin() * 0.08, 0.0)) * Mat4::rotate_y(a.time * 3.0 + b.pos.z)));
            g.mesh(&props.bit);
        }
        // bug eyes
        for bug in &a.level.bugs {
            if !bug.alive {
                continue;
            }
            let facing = if bug.dir > 0.0 { (bug.b - bug.a).x.atan2((bug.b - bug.a).z) } else { (bug.a - bug.b).x.atan2((bug.a - bug.b).z) };
            let root = Mat4::translate(bug.pos + vec3(0.0, 0.45, 0.0)) * Mat4::rotate_y(facing);
            for side in [-0.15f32, 0.15] {
                g.model(&(root * Mat4::translate(vec3(side, 0.12, 0.42))));
                g.mesh(&props.bug_eye);
            }
        }

        // shadows
        g.pass(Pass::Mul);
        g.tex(0, &tex.shadow, true);
        let mut sh: Vec<V> = Vec::new();
        let mut shadow = |p: Vec3, r: f32| {
            if let Some((_, top)) = a.level.ground(p, p.y + 0.2) {
                let hgt = p.y - top;
                let k = (1.0 - hgt / 8.0).clamp(0.0, 1.0);
                if k > 0.0 {
                    let rr = r * (1.0 + hgt * 0.08);
                    quad_flat(&mut sh, vec3(p.x, top + 0.03, p.z), rr, rgba(1.0, 1.0, 1.0, k * 0.9));
                }
            }
        };
        shadow(a.pip.pos, 0.6);
        for bug in &a.level.bugs {
            if bug.alive {
                shadow(bug.pos + vec3(0.0, 0.05, 0.0), 0.55);
            }
        }
        for b in &a.balls {
            if (b.pos - a.pip.pos).length() < 30.0 {
                shadow(b.pos - vec3(0.0, b.r, 0.0), b.r * 1.1);
            }
        }
        for c in &a.level.capsules {
            if !c.2 {
                shadow(c.1 - vec3(0.0, 0.4, 0.0), 0.45);
            }
        }
        g.model(&Mat4::IDENTITY);
        g.tris(&sh);

        // additive: traces, ghosts, glows, beams, particles
        g.pass(Pass::Add);
        g.tex(0, &tex.glow, true);
        g.model(&Mat4::IDENTITY);
        g.mesh(&a.scene.traces);
        // ghost platforms: faint, brighter close to Pip
        for (i, s) in a.level.solids.iter().enumerate() {
            if s.kind != Kind::Ghost {
                continue;
            }
            let d = (s.pos - a.pip.pos).length();
            let k = 0.05 + (1.0 - d / 4.0).clamp(0.0, 1.0) * 0.35 + ((a.time * 3.0 + i as f32).sin() * 0.5 + 0.5) * 0.04;
            if let Some(m) = &a.scene.dynamic[i] {
                g.tex(0, &tex.mats[Mat::Tile.index()], false);
                let mut tinted: Vec<V> = m.i.iter().map(|&ix| m.v[ix as usize]).collect();
                for v in &mut tinted {
                    v.c = rgba(0.3 * k, 0.85 * k, 1.0 * k, 1.0);
                }
                g.model(&s.matrix());
                g.tris(&tinted);
            }
        }
        g.tex(0, &tex.glow, true);
        let right = vec3(view.0[0][0], view.0[0][1], view.0[0][2]);
        let up = vec3(view.0[1][0], view.0[1][1], view.0[1][2]);
        let mut spr: Vec<V> = Vec::new();
        for d in &a.level.deco {
            if let Deco::Lamp { pos, size, color } = d {
                let pulse = 0.85 + 0.15 * (a.time * 2.0 + pos.x).sin();
                sprite(&mut spr, *pos, *size * pulse, rgba(color[0] * 0.7, color[1] * 0.7, color[2] * 0.7, 1.0), right, up);
            }
        }
        for b in &a.level.bits {
            if !b.taken {
                sprite(&mut spr, b.pos, 0.9, rgba(0.15, 0.5, 0.55, 1.0), right, up);
            }
        }
        for c in &a.level.capsules {
            if !c.2 {
                sprite(&mut spr, c.1, 2.0, rgba(0.6, 0.45, 0.15, 1.0), right, up);
            }
        }
        if let (Some(cp), false) = (a.level.core, a.level.core_taken) {
            let zc = a.level.zone.color();
            sprite(&mut spr, cp, 4.5 + (a.time * 3.0).sin() * 0.4, rgba(zc[0] * 0.8, zc[1] * 0.8, zc[2] * 0.8, 1.0), right, up);
            // a beam up from the core so it can be found
            column(&mut spr, cp, 0.5, 40.0, rgba(zc[0] * 0.3, zc[1] * 0.3, zc[2] * 0.3, 1.0), a.cam_pos);
        }
        // the hub's gates
        for gt in &a.level.gates {
            let zc = gt.zone.color();
            let done = self.save.cores & (1 << gt.zone.index()) != 0;
            let k = if done { 1.0 } else { 0.55 + 0.25 * (a.time * 2.5).sin() };
            column(&mut spr, gt.pos, 1.6, 4.0, rgba(zc[0] * 0.35 * k, zc[1] * 0.35 * k, zc[2] * 0.35 * k, 1.0), a.cam_pos);
            sprite(&mut spr, gt.pos + vec3(0.0, 0.3, 0.0), 4.0, rgba(zc[0] * 0.5 * k, zc[1] * 0.5 * k, zc[2] * 0.5 * k, 1.0), right, up);
        }
        // checkpoints
        for &c in &a.level.checkpoints {
            let on = (a.respawn - c).length() < 0.5;
            let col = if on { rgba(0.2, 0.7, 0.35, 1.0) } else { rgba(0.08, 0.2, 0.12, 1.0) };
            column(&mut spr, c, 0.9, 1.5, col, a.cam_pos);
        }
        // lasers
        for h in &a.level.hazards {
            let flick = 0.8 + 0.2 * (a.time * 40.0).sin();
            column(&mut spr, h.pos, h.r, h.h, rgba(0.9 * flick, 0.15, 0.2, 1.0), a.cam_pos);
            sprite(&mut spr, h.pos + vec3(0.0, 0.1, 0.0), 2.2, rgba(1.0, 0.3, 0.3, 1.0), right, up);
            sprite(&mut spr, h.pos + vec3(0.0, h.h, 0.0), 1.6, rgba(1.0, 0.3, 0.3, 1.0), right, up);
        }
        // archive beams
        for d in &a.level.deco {
            if let Deco::Beam { pos, h, color } = d {
                if *h > 0.0 {
                    column(&mut spr, *pos, 0.45, *h, rgba(color[0] * 0.12, color[1] * 0.12, color[2] * 0.12, 1.0), a.cam_pos);
                }
            }
        }
        // jets
        if a.pip.hover > 0.0 && a.pip.visible {
            for j in pose.jets {
                let f = 0.8 + 0.4 * (a.time * 50.0 + j.x).sin();
                sprite(&mut spr, j - vec3(0.0, 0.15, 0.0), 0.7 * f, rgba(1.0, 0.6, 0.25, 1.0), right, up);
            }
        }
        // dash trail
        if a.pip.dash > 0.0 {
            sprite(&mut spr, pose.centre, 2.0, rgba(0.2, 0.6, 0.8, 1.0), right, up);
        }
        if a.level.zone == Zone::Hub && eggs::snowing() {
            eggs::snow(&mut spr, a.cam_pos, a.time, right, up);
        }
        g.tris(&spr);
        // particles (stars)
        g.tex(0, &tex.star, true);
        let mut pv: Vec<V> = Vec::new();
        for p in &a.particles {
            let k = 1.0 - p.life / p.max;
            sprite(&mut pv, p.pos, p.size * (0.5 + k), rgba(p.color[0] * k, p.color[1] * k, p.color[2] * k, 1.0), right, up);
        }
        // collected bits fly up and fade
        for b in &a.level.bits {
            if b.taken && b.t < 0.4 {
                let k = 1.0 - b.t / 0.4;
                sprite(&mut pv, b.pos + vec3(0.0, b.t * 3.0, 0.0), 0.9 * k + 0.2, rgba(0.4 * k, 1.0 * k, 1.0 * k, 1.0), right, up);
            }
        }
        g.tris(&pv);
        // checkpoint and capsule rings on the floor
        g.tex(0, &tex.ring, true);
        let mut rv: Vec<V> = Vec::new();
        for &c in &a.level.checkpoints {
            let pulse = 1.0 + 0.1 * (a.time * 3.0).sin();
            quad_flat(&mut rv, c + vec3(0.0, 0.04, 0.0), 1.6 * pulse, rgba(0.2, 0.8, 0.4, 1.0));
        }
        for gt in &a.level.gates {
            let zc = gt.zone.color();
            for k in 0..3 {
                let t = (a.time * 0.5 + k as f32 / 3.0).fract();
                quad_flat(&mut rv, gt.pos + vec3(0.0, 0.04, 0.0), 0.6 + t * 2.2, rgba(zc[0] * (1.0 - t), zc[1] * (1.0 - t), zc[2] * (1.0 - t), 1.0));
            }
        }
        g.tris(&rv);

        self.draw_hud();
        self.update_lcd();
        self.g.end();
    }

    fn draw_hud(&mut self) {
        let a = &self.area;
        let g = &mut self.g;
        let f = &self.fonts;
        let white = rgba(1.0, 1.0, 1.0, 1.0);
        let cyan = rgba(0.45, 0.95, 1.0, 1.0);
        if self.phase == Phase::Title {
            let k = (self.title_t / 1.2).min(1.0);
            g.text_shadow(&f.big, "PIP", 320.0, 170.0, 1.6, rgba(1.0, 1.0, 1.0, k), Align::Center);
            g.text_shadow(&f.hud, "INSIDE THE TANDEM", 320.0, 214.0, 1.0, rgba(0.45, 0.95, 1.0, k), Align::Center);
            if (self.title_t * 2.0) as i32 % 2 == 0 && self.title_t > 1.0 {
                g.text_shadow(&f.hud, "PRESS START", 320.0, 380.0, 0.9, white, Align::Center);
            }
            g.text(&f.small, "INTELLA STUDIOS 2003", 320.0, 456.0, 1.0, rgba(1.0, 1.0, 1.0, 0.5), Align::Center);
            if let Some(z) = self.eggs.warp {
                g.text_shadow(&f.small, &format!("DEV WARP: {}", z.name()), 320.0, 330.0, 1.1, rgba(1.0, 0.6, 0.3, 1.0), Align::Center);
            }
            if self.eggs.gold {
                g.text_shadow(&f.small, "GOLDEN PIP", 320.0, 240.0, 1.0, rgba(1.0, 0.8, 0.3, 1.0), Align::Center);
            }
            return;
        }
        // bits
        g.text_shadow(&f.hud, &format!("{}", self.save.bits), 64.0, 44.0, 1.0, cyan, Align::Left);
        g.image(&self.tex.glow, 22.0, 16.0, 36.0, 36.0, [0.0, 0.0], [1.0, 1.0], rgba(0.4, 1.0, 1.0, 0.9));
        g.text_shadow(&f.small, "BITS", 64.0, 62.0, 1.0, rgba(1.0, 1.0, 1.0, 0.6), Align::Left);
        // battery
        for k in 0..3 {
            let on = (k as u32) < a.pip.health;
            g.rect(560.0 + k as f32 * 22.0, 22.0, 18.0, 28.0, rgba(0.0, 0.0, 0.0, 0.4));
            if on {
                g.rect(563.0 + k as f32 * 22.0, 25.0, 12.0, 22.0, if a.pip.health == 1 { rgba(1.0, 0.45, 0.3, 1.0) } else { rgba(0.4, 1.0, 0.6, 1.0) });
            }
        }
        // capsules found (in the hub: all eight; in a zone: this zone's)
        let caps = self.save.capsules.count_ones();
        g.text_shadow(&f.small, &format!("CAPSULES {}/8   CORES {}/4", caps, self.save.cores.count_ones()), 618.0, 72.0, 1.0, rgba(1.0, 0.85, 0.5, 0.9), Align::Right);
        // run timer
        if let Some((_, t0)) = a.run {
            let t = a.time - t0;
            g.text_shadow(&f.hud, &format!("{}:{:05.2}", (t / 60.0) as u32, t % 60.0), 320.0, 46.0, 1.1, white, Align::Center);
        } else if let Some((t, rec)) = a.last_run {
            if a.banner.is_none() || rec {
                g.text_shadow(&f.small, &format!("RUN {:.2}s{}", t, if rec { "  NEW BEST!" } else { "" }), 320.0, 40.0, 1.1, rgba(1.0, 0.85, 0.4, 1.0), Align::Center);
            }
        }
        // banner
        if let (Some((text, t)), None) = (&a.banner, self.pause) {
            let k = (t / 0.4).min(1.0);
            let w = f.hud.width(text, 0.8) + 40.0;
            g.rect(320.0 - w / 2.0, 92.0, w, 40.0, rgba(0.0, 0.05, 0.08, 0.55 * k));
            g.text_shadow(&f.hud, text, 320.0, 122.0, 0.8, rgba(1.0, 1.0, 1.0, k), Align::Center);
        }
        // hints and prompts
        let mut prompt: Option<String> = None;
        for h in &a.level.hints {
            let d = a.pip.pos - h.pos;
            if d.x * d.x + d.z * d.z < h.radius * h.radius {
                prompt = Some(h.text.to_string());
            }
        }
        for gt in &a.level.gates {
            let d = a.pip.pos - gt.pos;
            if d.x * d.x + d.z * d.z < 3.0 * 3.0 {
                let done = self.save.cores & (1 << gt.zone.index()) != 0;
                prompt = Some(format!("I  ENTER {}{}", gt.zone.name(), if done { "  (CORE FOUND)" } else { "" }));
            }
        }
        // archive labels
        if a.level.zone == Zone::Hub {
            let vp = self.g.vp;
            for i in 0..8 {
                let p = levels::pedestal(i);
                if (a.pip.pos - p).length() < 4.0 {
                    if let Some((x, y)) = project(&vp, p + vec3(0.0, 1.4, 0.0)) {
                        let name = if self.save.capsules & (1 << i) != 0 { ARTIFACTS[i] } else { "? ? ?" };
                        self.g.text_shadow(&f.small, name, x, y, 1.0, rgba(0.7, 0.95, 1.0, 1.0), Align::Center);
                    }
                }
            }
        }
        let g = &mut self.g;
        if let (Some(p), None) = (prompt, self.pause) {
            // clear of the controller LCD's mirror in the bottom left
            let w = f.small.width(&p, 1.1) + 36.0;
            let x = (220.0 + w / 2.0).max(320.0).min(634.0 - w / 2.0);
            g.rect(x - w / 2.0, 410.0, w, 34.0, rgba(0.0, 0.04, 0.06, 0.6));
            g.text(&f.small, &p, x, 434.0, 1.1, white, Align::Center);
        }
        // the ending
        if let Phase::Ending(t) = self.phase {
            let lines = ["SYSTEM BOOT COMPLETE", "", "PIP: INSIDE THE TANDEM", "A TECH DEMO FOR THE INTELLA TANDEM", "", "THANK YOU FOR PLAYING"];
            for (k, l) in lines.iter().enumerate() {
                let al = ((t - k as f32 * 0.6) / 0.6).clamp(0.0, 1.0);
                g.text_shadow(&f.hud, l, 320.0, 150.0 + k as f32 * 34.0, 0.8, rgba(1.0, 1.0, 1.0, al), Align::Center);
            }
        }
        // pause
        if let Some(sel) = self.pause {
            g.rect(0.0, 0.0, 640.0, 480.0, rgba(0.0, 0.03, 0.05, 0.55));
            g.text_shadow(&f.big, "PAUSED", 320.0, 118.0, 0.7, white, Align::Center);
            for (k, it) in PAUSE_ITEMS.iter().enumerate() {
                let y = 186.0 + k as f32 * 36.0;
                let on = k == sel;
                if on {
                    g.rect(140.0, y - 26.0, 360.0, 36.0, rgba(0.3, 0.9, 1.0, 0.2));
                }
                g.text_shadow(&f.hud, it, 320.0, y, 0.75, if on { cyan } else { rgba(1.0, 1.0, 1.0, 0.7) }, Align::Center);
            }
            let rec = self.save.best_run;
            let mut lines = Vec::new();
            for (k, name) in ["CLOCK", "DISC", "FORGE", "PAD", "MAINBOARD"].iter().enumerate() {
                if rec[k] > 0.0 {
                    lines.push(format!("{} RUN {:.2}s", name, rec[k]));
                }
            }
            if self.save.bowled > 0 {
                lines.push(format!("STRIKES {}", self.save.bowled));
            }
            // the bottom left belongs to the controller LCD's on-screen mirror
            g.text(&f.small, &format!("MUSIC IN FLASH {}/5   IN RAM {:.1} MB", self.flash.count_ones(), self.audio.song_ram() as f32 / 1048576.0), 425.0, 400.0, 0.9, rgba(1.0, 1.0, 1.0, 0.55), Align::Center);
            g.text(&f.small, "SELECT: CD OR GAME MUSIC", 425.0, 420.0, 0.9, rgba(1.0, 1.0, 1.0, 0.55), Align::Center);
            g.text(&f.small, &lines.join("   "), 425.0, 444.0, 0.9, rgba(1.0, 0.85, 0.5, 0.8), Align::Center);
            if let Some((text, t)) = &a.banner {
                let k = (t / 0.4).min(1.0);
                g.text_shadow(&f.small, text, 320.0, 150.0, 1.0, rgba(1.0, 0.85, 0.4, k), Align::Center);
            }
        }
        // fades
        let fade = match self.phase {
            Phase::Leaving(t, _) => t / 0.6,
            Phase::Loading(..) => 1.0,
            Phase::Arriving(t) => 1.0 - t / 0.6,
            _ => a.fall_fade,
        };
        if fade > 0.0 {
            g.rect(0.0, 0.0, 640.0, 480.0, rgba(0.0, 0.0, 0.0, fade.min(1.0)));
        }
        if let Phase::Loading(to, _) = self.phase {
            match &self.load {
                Load::Insert(t) => {
                    let k = (t / 0.3).min(1.0);
                    g.text_shadow(&f.hud, "PLEASE INSERT THE PIP DISC", 320.0, 200.0, 1.0, rgba(1.0, 1.0, 1.0, k), Align::Center);
                    g.text(&f.small, &format!("{} IS NEEDED TO LOAD {}", "THE DISC", to.name()), 320.0, 236.0, 1.0, rgba(0.45, 0.95, 1.0, 0.8 * k), Align::Center);
                    let blink = (t * 2.0) as i32 % 2 == 0;
                    g.text(&f.small, bay_text(self.bay), 320.0, 276.0, 1.1, rgba(1.0, 0.85, 0.5, if blink { k } else { 0.6 * k }), Align::Center);
                    g.text(&f.small, "TIP: PAUSE, COPY MUSIC TO FLASH: THEN PLAY DISC-FREE", 320.0, 320.0, 0.9, rgba(1.0, 1.0, 1.0, 0.45 * k), Align::Center);
                    g.text(&f.small, "II  BACK", 600.0, 450.0, 1.0, rgba(1.0, 1.0, 1.0, 0.7 * k), Align::Right);
                }
                Load::Reading(_, t) if *t > 0.25 => {
                    let dots = ".".repeat(1 + (*t * 3.0) as usize % 3);
                    g.text(&f.small, &format!("LOADING {}{}", to.name(), dots), 600.0, 450.0, 1.0, rgba(1.0, 1.0, 1.0, 0.7), Align::Right);
                }
                _ => {}
            }
        }
        // the music CD
        if self.cd_on && self.phase != Phase::Title {
            if let Some((t, secs)) = cd::position() {
                let s = format!("CD  TRACK {:02}  {}:{:02}", t + 1, (secs / 60.0) as u32, secs as u32 % 60);
                g.text_shadow(&f.small, &s, 618.0, 96.0, 1.0, rgba(0.75, 0.9, 1.0, 0.85), Align::Right);
            }
        }
    }

    fn update_lcd(&mut self) {
        let a = &self.area;
        let view = match self.phase {
            Phase::Title => View::Title,
            Phase::Cheer(_) | Phase::Ending(_) => View::Cheer,
            Phase::Loading(..) if matches!(self.load, Load::Insert(_)) => View::Message("INSERT DISC"),
            Phase::Loading(..) => View::Message("LOADING"),
            _ if self.pause.is_some() => View::Paused,
            _ => View::Play {
                face: a.pip.face,
                bits: self.save.bits,
                health: a.pip.health,
                capsules: zone_capsules(a.level.zone, self.save.capsules),
                timer: a.run.map(|r| a.time - r.1),
                level: &a.level,
                pip: a.pip.pos,
                cam_yaw: a.cam_yaw,
                cores: self.save.cores,
            },
        };
        self.lcd.update(view);
    }
}

/// The two capsule bits belonging to a zone, as bits 0 and 1.
fn zone_capsules(z: Zone, all: u8) -> u32 {
    let base = match z {
        Zone::Clock => 0,
        Zone::Disc => 2,
        Zone::Forge => 4,
        Zone::Pad => 6,
        Zone::Hub => return 0,
    };
    ((all >> base) & 3) as u32
}

fn update_particles(ps: &mut Vec<Particle>, dt: f32) {
    for p in ps.iter_mut() {
        p.life += dt;
        p.vel.y -= p.gravity * dt;
        p.pos = p.pos + p.vel * dt;
    }
    ps.retain(|p| p.life < p.max);
}

fn sprite(out: &mut Vec<V>, p: Vec3, size: f32, c: u32, right: Vec3, up: Vec3) {
    let r = right * (size * 0.5);
    let u = up * (size * 0.5);
    let v = |q: Vec3, uv: [f32; 2]| V { p: [q.x, q.y, q.z], uv, c, n: [0.0, 1.0, 0.0] };
    let (a, b, cc, d) = (p - r - u, p + r - u, p + r + u, p - r + u);
    out.extend_from_slice(&[v(a, [0.0, 1.0]), v(b, [1.0, 1.0]), v(cc, [1.0, 0.0]), v(a, [0.0, 1.0]), v(cc, [1.0, 0.0]), v(d, [0.0, 0.0])]);
}

fn quad_flat(out: &mut Vec<V>, p: Vec3, r: f32, c: u32) {
    let v = |x: f32, z: f32, uv: [f32; 2]| V { p: [p.x + x, p.y, p.z + z], uv, c, n: [0.0, 1.0, 0.0] };
    out.extend_from_slice(&[v(-r, -r, [0.0, 0.0]), v(r, -r, [1.0, 0.0]), v(r, r, [1.0, 1.0]), v(-r, -r, [0.0, 0.0]), v(r, r, [1.0, 1.0]), v(-r, r, [0.0, 1.0])]);
}

/// A vertical glowing column facing the camera (beams, lasers, gates).
fn column(out: &mut Vec<V>, base: Vec3, r: f32, h: f32, c: u32, cam: Vec3) {
    let to = vec3(cam.x - base.x, 0.0, cam.z - base.z).normalize();
    let side = vec3(-to.z, 0.0, to.x) * r;
    let top = base + vec3(0.0, h, 0.0);
    let v = |q: Vec3, uv: [f32; 2]| V { p: [q.x, q.y, q.z], uv, c, n: [0.0, 1.0, 0.0] };
    // the glow texture's middle row: bright in the centre, soft at the sides
    out.extend_from_slice(&[
        v(base - side, [0.0, 0.5]),
        v(base + side, [1.0, 0.5]),
        v(top + side, [1.0, 0.5]),
        v(base - side, [0.0, 0.5]),
        v(top + side, [1.0, 0.5]),
        v(top - side, [0.0, 0.5]),
    ]);
}

#[allow(dead_code)]
fn unused(_: Motion, _: Shape, _: &[Option<Mesh>], _: usize) {
    let _ = PAINT_N;
}

/// A frame while songs are copied to flash.
fn copy_frame(g: &mut Gfx, f: &Fonts, k: usize) {
    g.begin();
    g.b().clear_target(cmd::CLEAR_COLOR | cmd::CLEAR_DEPTH, tandem::gpu::rgb(3, 8, 10), 1.0);
    g.text_shadow(&f.hud, "COPYING MUSIC TO FLASH", 320.0, 220.0, 0.9, rgba(1.0, 1.0, 1.0, 1.0), Align::Center);
    g.rect(220.0, 250.0, 200.0, 4.0, rgba(1.0, 1.0, 1.0, 0.15));
    g.rect(220.0, 250.0, 200.0 * (k as f32 + 1.0) / 5.0, 4.0, rgba(0.35, 0.95, 1.0, 1.0));
    g.text(&f.small, "DO NOT SWITCH OFF THE CONSOLE", 320.0, 290.0, 1.0, rgba(1.0, 1.0, 1.0, 0.5), Align::Center);
    g.end();
}
