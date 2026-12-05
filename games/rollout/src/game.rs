//! ROLLOUT's game: the title screen (with the marble running the track on
//! its own behind it), the countdown, the run, the crash, and the results.

use tandem::cmd;
use tandem::disc;
use tandem::gpu::Texture;
use tandem::math::{vec3, Mat4, Vec3};
use tandem::sound::{self, Sample};
use tandem::{buttons, Pad};

use crate::ball::{self, Ball, Event, Input};
use crate::gfx::{self, rgba, Align, Font, Gfx, Light, Mesh, Pass, V};
use crate::mesh;
use crate::track::{self, zone_colors, zone_of, Chunk, Track, ROW};

const DT: f32 = 1.0 / 60.0;
const RATE: u32 = 22_050;

const V_MUSIC: u32 = 0;
const V_ROLL: u32 = 1;
const V_FX: u32 = 4;
const FX_VOICES: u32 = 8;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Fx {
    Jump,
    Land,
    Gem,
    Boost,
    Crash,
    Fall,
    Select,
    Beep,
    Go,
    Zone,
}

const FX_FILES: [(&str, Fx, f32); 10] = [
    ("JUMP", Fx::Jump, 0.45),
    ("LAND", Fx::Land, 0.5),
    ("GEM", Fx::Gem, 0.45),
    ("BOOST", Fx::Boost, 0.55),
    ("CRASH", Fx::Crash, 0.8),
    ("FALL", Fx::Fall, 0.6),
    ("SELECT", Fx::Select, 0.5),
    ("BEEP", Fx::Beep, 0.45),
    ("GO", Fx::Go, 0.5),
    ("ZONE", Fx::Zone, 0.6),
];

struct Audio {
    fx: Vec<(Fx, Sample, f32)>,
    roll: Sample,
    music: Sample,
    next: u32,
    music_vol: f32,
    music_target: f32,
}

impl Audio {
    fn play(&mut self, f: Fx, pitch: f32) {
        if let Some((_, s, v)) = self.fx.iter().find(|x| x.0 == f) {
            let voice = V_FX + self.next;
            self.next = (self.next + 1) % FX_VOICES;
            s.play(voice, false, 0);
            sound::set(voice, *v, 0.0, pitch);
        }
    }

    fn update(&mut self, dt: f32) {
        self.music_vol += (self.music_target - self.music_vol) * (dt * 2.0).min(1.0);
        sound::set(V_MUSIC, self.music_vol, 0.0, 1.0);
    }
}

struct Tex {
    tile: Texture,
    side: Texture,
    env: Texture,
    glow: Texture,
    shadow: Texture,
    white: Texture,
    marble: Texture,
}

struct Fonts {
    hud: Font,
    big: Font,
    small: Font,
}

#[derive(Clone, Copy, PartialEq)]
enum Cause {
    Crash,
    Fell,
}

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Title,
    Count(f32),
    Play,
    Pause(usize),
    Dead(f32, Cause),
    Results(Cause),
}

#[derive(Clone, Copy, Default)]
struct Best {
    score: u32,
    distance: u32,
    runs: u32,
}

impl Best {
    fn load() -> Best {
        let Some(b) = tandem::save::read("best") else { return Best::default() };
        let w = |i: usize| b.get(i * 4..i * 4 + 4).map(|s| u32::from_le_bytes(s.try_into().unwrap())).unwrap_or(0);
        Best { score: w(0), distance: w(1), runs: w(2) }
    }

    fn save(&self) {
        let mut b = Vec::new();
        for v in [self.score, self.distance, self.runs] {
            b.extend(v.to_le_bytes());
        }
        let _ = tandem::save::write("best", &b);
    }
}

struct Particle {
    p: Vec3,
    v: Vec3,
    life: f32,
    max: f32,
    size: f32,
    c: [f32; 3],
}

struct Run {
    track: Track,
    ball: Ball,
    gems: u32,
    /// Zone shown in the banner, and how long it has shown.
    zone: usize,
    banner: f32,
    time: f32,
    /// Where the run ended (the marble keeps falling after).
    end: Option<f32>,
}

impl Run {
    fn new(seed: u32) -> Run {
        let track = Track::new(seed);
        let ball = Ball::new(&track);
        Run { track, ball, gems: 0, zone: 0, banner: 0.0, time: 0.0, end: None }
    }

    fn distance(&self) -> u32 {
        self.end.unwrap_or(self.ball.d()).max(0.0) as u32
    }

    fn score(&self) -> u32 {
        self.distance() + self.gems * 25
    }
}

struct Game {
    g: Gfx,
    tex: Tex,
    fonts: Fonts,
    audio: Audio,
    marble: Mesh,
    gem: Mesh,
    run: Run,
    phase: Phase,
    prev: Pad,
    best: Best,
    new_best: bool,
    particles: Vec<Particle>,
    /// Meshes the GPU may still be reading: freed a few frames later.
    retired: Vec<(u64, Chunk)>,
    frame: u64,
    cam: Vec3,
    cam_y: f32,
    lean: f32,
    sky: ([f32; 3], [f32; 3], [f32; 3]),
    t: f32,
    shake: f32,
}

// ------------------------------------------------------------ loading

fn wait_frame(g: &mut Gfx, progress: f32) {
    g.begin();
    g.b().clear_target(cmd::CLEAR_COLOR | cmd::CLEAR_DEPTH, tandem::gpu::rgb(4, 3, 12), 1.0);
    g.rect(240.0, 300.0, 160.0, 4.0, rgba(1.0, 1.0, 1.0, 0.15));
    g.rect(240.0, 300.0, 160.0 * progress, 4.0, rgba(1.0, 0.35, 0.8, 1.0));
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

fn pcm(bytes: Vec<u8>) -> Sample {
    Sample { data: bytes, format: tandem::lumen::snd::PCM16, rate: RATE }
}

fn load(g: &mut Gfx) -> (Tex, Fonts, Audio) {
    let tex = |g: &mut Gfx, n: &str, p: f32| gfx::load_texture(&load_file(g, &format!("TEX/{}.LZ", n), p)).expect("texture");
    let tile = tex(g, "TILE", 0.05);
    let side = tex(g, "SIDE", 0.1);
    let env = tex(g, "ENV", 0.15);
    let glow = tex(g, "GLOW", 0.2);
    let shadow = tex(g, "SHADOW", 0.25);
    let hud = Font::load(&load_file(g, "FONT/HUD.LZ", 0.3)).expect("font");
    let big = Font::load(&load_file(g, "FONT/BIG.LZ", 0.35)).expect("font");
    let small = Font::load(&load_file(g, "FONT/SMALL.LZ", 0.4)).expect("font");
    let fx = FX_FILES.iter().enumerate().map(|(k, (n, f, v))| (*f, pcm(load_file(g, &format!("SND/{}.LZ", n), 0.45 + k as f32 * 0.03)), *v)).collect();
    let roll = pcm(load_file(g, "SND/ROLL.LZ", 0.8));
    let music = Sample::adpcm(load_file(g, "SND/ROLLOUT.ADP", 0.95), RATE);
    // the marble: pale chrome with two coloured bands, so you can see it roll
    let marble: Vec<u32> = (0..32 * 16)
        .map(|i| {
            let (u, v) = (i % 32, i / 32);
            if (7..9).contains(&v) {
                0xFFFF50C8
            } else if u % 16 < 2 {
                0xFF40E0FF
            } else {
                0xFF9098A8
            }
        })
        .collect();
    let t = Tex { tile, side, env, glow, shadow, white: Texture::argb(0, 0, &[0xFFFFFFFF]), marble: Texture::argb(5, 4, &marble) };
    let audio = Audio { fx, roll, music, next: 0, music_vol: 0.0, music_target: 0.0 };
    (t, Fonts { hud, big, small }, audio)
}

pub fn run() {
    tandem::log("ROLLOUT booting");
    let mut g = Gfx::new();
    let (tex, fonts, audio) = load(&mut g);
    audio.music.play(V_MUSIC, true, 0);
    sound::set(V_MUSIC, 0.0, 0.0, 1.0);
    audio.roll.play(V_ROLL, true, 0);
    sound::set(V_ROLL, 0.0, 0.0, 1.0);
    let run = Run::new(0xC0FFEE);
    let sky = zone_colors(0);
    let cam = run.ball.p;
    let mut game = Game {
        g,
        tex,
        fonts,
        audio,
        marble: mesh::sphere(ball::R, 18, 12, 0xFFFFFFFF),
        gem: mesh::octahedron(0.35, 0.5, 0xFFFFFFFF),
        run,
        phase: Phase::Title,
        prev: Pad::default(),
        best: Best::load(),
        new_best: false,
        particles: Vec::new(),
        retired: Vec::new(),
        frame: 0,
        cam,
        cam_y: cam.y,
        lean: 0.0,
        sky,
        t: 0.0,
        shake: 0.0,
    };
    game.audio.music_target = 0.35;
    loop {
        let pad = Pad::read();
        game.update(&pad);
        game.prev = pad;
        game.draw();
        tandem::vsync();
    }
}

// ------------------------------------------------------------ update

impl Game {
    fn pressed(&self, pad: &Pad, b: u32) -> bool {
        pad.pressed(&self.prev, b)
    }

    fn start_run(&mut self) {
        let seed = (tandem::frame() as u32).wrapping_mul(2654435761) ^ 0x5EED;
        self.retire_all();
        self.run = Run::new(seed);
        self.particles.clear();
        self.cam = self.run.ball.p;
        self.cam_y = self.cam.y;
        self.new_best = false;
        self.phase = Phase::Count(3.0);
        self.audio.music_target = 0.55;
        self.audio.play(Fx::Beep, 1.0);
    }

    fn to_title(&mut self) {
        self.retire_all();
        self.run = Run::new(tandem::frame() as u32 | 1);
        self.particles.clear();
        self.cam = self.run.ball.p;
        self.cam_y = self.cam.y;
        self.phase = Phase::Title;
        self.audio.music_target = 0.35;
    }

    fn retire_all(&mut self) {
        let f = self.frame;
        for c in self.run.track.chunks.drain(..) {
            self.retired.push((f, c));
        }
    }

    fn update(&mut self, pad: &Pad) {
        self.frame += 1;
        self.t += DT;
        self.audio.update(DT);
        // free meshes the GPU is done with (two frames in flight at most)
        let f = self.frame;
        self.retired.retain(|(at, _)| f - *at < 4);
        self.shake = (self.shake - DT * 2.0).max(0.0);

        let steer_in = {
            let mut s = pad.lx;
            if pad.held(buttons::LEFT) {
                s = -1.0;
            }
            if pad.held(buttons::RIGHT) {
                s = 1.0;
            }
            if s.abs() < 0.15 {
                0.0
            } else {
                s
            }
        };
        let jump_in = self.pressed(pad, buttons::I);

        match self.phase {
            Phase::Title => {
                let inp = ball::autopilot(&self.run.ball, &self.run.track);
                if self.step(inp) {
                    // the demo crashed: start it again quietly
                    self.to_title();
                }
                if self.pressed(pad, buttons::START) || self.pressed(pad, buttons::I) {
                    self.audio.play(Fx::Select, 1.0);
                    self.start_run();
                }
            }
            Phase::Count(t) => {
                let nt = t - DT;
                if nt.ceil() < t.ceil() && nt > 0.0 {
                    self.audio.play(Fx::Beep, 1.0);
                }
                if nt <= 0.0 {
                    self.audio.play(Fx::Go, 1.0);
                    self.phase = Phase::Play;
                } else {
                    self.phase = Phase::Count(nt);
                }
                self.follow(0.0);
            }
            Phase::Play => {
                if self.pressed(pad, buttons::START) {
                    self.phase = Phase::Pause(0);
                    self.audio.music_target = 0.15;
                    sound::set(V_ROLL, 0.0, 0.0, 1.0);
                    self.audio.play(Fx::Select, 1.0);
                    return;
                }
                self.run.time += DT;
                if self.step(Input { steer: steer_in, jump: jump_in }) {
                    // step() set the phase to Dead
                }
            }
            Phase::Pause(sel) => {
                let n = 3;
                if self.pressed(pad, buttons::UP) {
                    self.phase = Phase::Pause((sel + n - 1) % n);
                    self.audio.play(Fx::Beep, 1.0);
                } else if self.pressed(pad, buttons::DOWN) {
                    self.phase = Phase::Pause((sel + 1) % n);
                    self.audio.play(Fx::Beep, 1.0);
                } else if self.pressed(pad, buttons::START) || self.pressed(pad, buttons::II) || (self.pressed(pad, buttons::I) && sel == 0) {
                    self.phase = Phase::Play;
                    self.audio.music_target = 0.55;
                } else if self.pressed(pad, buttons::I) {
                    self.audio.play(Fx::Select, 1.0);
                    if sel == 1 {
                        self.start_run();
                    } else {
                        self.to_title();
                    }
                }
            }
            Phase::Dead(t, cause) => {
                self.particles_step();
                let nt = t + DT;
                if cause == Cause::Fell {
                    // keep falling, the camera watching from the edge
                    let b = &mut self.run.ball;
                    b.v.y -= 26.0 * DT;
                    b.v.z *= 1.0 - 2.0 * DT;
                    b.v.x *= 1.0 - 2.0 * DT;
                    b.p = b.p + b.v * DT;
                }
                self.phase = if nt > 1.6 { Phase::Results(cause) } else { Phase::Dead(nt, cause) };
            }
            Phase::Results(_) => {
                self.particles_step();
                if self.pressed(pad, buttons::I) || self.pressed(pad, buttons::START) {
                    self.audio.play(Fx::Select, 1.0);
                    self.start_run();
                } else if self.pressed(pad, buttons::II) {
                    self.audio.play(Fx::Beep, 1.0);
                    self.to_title();
                }
            }
        }
        // the sky follows the zone ahead
        let want = zone_colors(zone_of(self.run.ball.d() + 40.0));
        let k = (DT * 1.5).min(1.0);
        let mix = |a: [f32; 3], b: [f32; 3]| [a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k, a[2] + (b[2] - a[2]) * k];
        self.sky = (mix(self.sky.0, want.0), mix(self.sky.1, want.1), mix(self.sky.2, want.2));
    }

    /// Advances the run one frame. Returns true if the marble was lost.
    fn step(&mut self, inp: Input) -> bool {
        let playing = self.phase == Phase::Play;
        let mut events = Vec::new();
        let r = &mut self.run;
        r.track.ensure(r.ball.d());
        let d = r.ball.d();
        for c in r.track.retire(d) {
            self.retired.push((self.frame, c));
        }
        for k in 0..2 {
            let jump = inp.jump && k == 0;
            r.ball.step(&r.track, Input { steer: inp.steer, jump }, DT * 0.5, &mut events);
            if events.iter().any(|e| matches!(e, Event::Crash | Event::Fell)) {
                break;
            }
        }
        // gems
        let p = r.ball.p;
        let mut got = 0;
        for g in r.track.gems.iter_mut().filter(|g| !g.taken) {
            let dv = g.p - p;
            if dv.dot(dv) < 1.3 * 1.3 {
                g.taken = true;
                got += 1;
            }
        }
        r.gems += got;
        let zone = zone_of(r.ball.d());
        let new_zone = zone != r.zone;
        if new_zone {
            r.zone = zone;
            r.banner = 2.5;
        }
        r.banner = (r.banner - DT).max(0.0);
        let speed = r.ball.speed();
        let grounded = r.ball.grounded;
        // the rolling rumble
        let roll = if grounded { (0.08 + speed * 0.006).min(0.35) } else { 0.0 };
        sound::set(V_ROLL, if playing { roll } else { roll * 0.4 }, 0.0, 0.6 + speed / 70.0);
        if got > 0 {
            self.audio.play(Fx::Gem, 1.0 + (self.run.gems % 5) as f32 * 0.06);
            for _ in 0..10 {
                self.spark(p, [1.0, 0.5, 0.9], 6.0, 0.5);
            }
        }
        if new_zone && playing {
            self.audio.play(Fx::Zone, 1.0);
        }
        let mut lost = None;
        for e in &events {
            match *e {
                Event::Jump => self.audio.play(Fx::Jump, 1.0),
                Event::Land(v) => {
                    if v > 4.0 {
                        self.audio.play(Fx::Land, 1.0);
                        self.shake = self.shake.max((v / 40.0).min(0.4));
                    }
                }
                Event::Boost => {
                    self.audio.play(Fx::Boost, 1.0);
                }
                Event::Crash => lost = Some(Cause::Crash),
                Event::Fell => lost = Some(Cause::Fell),
            }
        }
        if self.run.ball.boost > 0.0 && self.frame % 2 == 0 {
            let p = self.run.ball.p + vec3(0.0, -0.2, 0.6);
            self.spark(p, [1.0, 0.9, 0.4], 1.5, 0.35);
        }
        self.particles_step();
        if let Some(cause) = lost {
            if !playing {
                return true;
            }
            sound::set(V_ROLL, 0.0, 0.0, 1.0);
            if cause == Cause::Crash {
                self.audio.play(Fx::Crash, 1.0);
                self.shake = 0.6;
                let p = self.run.ball.p;
                for i in 0..60 {
                    let c = if i % 3 == 0 { [1.0, 0.4, 0.8] } else { [0.6, 0.9, 1.0] };
                    self.spark(p, c, 12.0, 1.2);
                }
            } else {
                self.audio.play(Fx::Fall, 1.0);
            }
            self.finish();
            self.phase = Phase::Dead(0.0, cause);
            return true;
        }
        self.follow(inp.steer);
        false
    }

    fn finish(&mut self) {
        self.run.end = Some(self.run.ball.d());
        let score = self.run.score();
        self.best.runs += 1;
        if score > self.best.score {
            self.best.score = score;
            self.new_best = self.best.runs > 1 || score > 0;
        }
        self.best.distance = self.best.distance.max(self.run.distance());
        self.best.save();
        self.audio.music_target = 0.25;
    }

    fn spark(&mut self, p: Vec3, c: [f32; 3], speed: f32, life: f32) {
        let mut h = (self.particles.len() as u32 + self.frame as u32 * 7919).wrapping_mul(2654435761);
        let mut rnd = || {
            h ^= h << 13;
            h ^= h >> 17;
            h ^= h << 5;
            (h >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0
        };
        let v = vec3(rnd(), rnd().abs() + 0.3, rnd()).normalize() * (speed * (0.4 + 0.6 * rnd().abs()));
        let life = life * (0.6 + 0.4 * rnd().abs());
        self.particles.push(Particle { p, v: v + self.run.ball.v * 0.3, life, max: life, size: 0.18 + rnd().abs() * 0.2, c });
    }

    fn particles_step(&mut self) {
        for p in &mut self.particles {
            p.life -= DT;
            p.v.y -= 14.0 * DT;
            p.p = p.p + p.v * DT;
        }
        self.particles.retain(|p| p.life > 0.0);
        if self.particles.len() > 400 {
            let n = self.particles.len() - 400;
            self.particles.drain(..n);
        }
    }

    fn follow(&mut self, steer: f32) {
        let b = &self.run.ball;
        let k = (DT * 6.0).min(1.0);
        self.cam.x += (b.p.x - self.cam.x) * (DT * 4.0).min(1.0);
        self.cam.z = b.p.z;
        // follow the track, not every bounce
        let ground = self.run.track.base_at(b.d()) + 0.5;
        let target_y = ground.max(b.p.y - 6.0).min(b.p.y + 1.0) * 0.5 + b.p.y * 0.5;
        self.cam_y += (target_y - self.cam_y) * k;
        self.lean += (steer - self.lean) * (DT * 5.0).min(1.0);
    }
}

// ------------------------------------------------------------ drawing

impl Game {
    fn draw(&mut self) {
        let g = &mut self.g;
        g.begin();
        let (_, top, horizon) = self.sky;
        g.b().clear_target(cmd::CLEAR_COLOR | cmd::CLEAR_DEPTH, gfx::rgb3(horizon), 1.0);
        // sky: dark above, glowing at the horizon, a hazy sun
        g.gradient(0.0, 250.0, gfx::rgb3(top), gfx::rgb3(horizon));
        g.gradient(250.0, 480.0, gfx::rgb3(horizon), gfx::rgb3([horizon[0] * 0.5, horizon[1] * 0.5, horizon[2] * 0.5]));
        let sun = [horizon[0] * 2.2 + 0.2, horizon[1] * 1.6 + 0.1, horizon[2] * 1.4 + 0.1];
        g.image(&self.tex.glow, 200.0, 120.0, 240.0, 240.0, [0.0, 0.0], [1.0, 1.0], rgba(sun[0], sun[1], sun[2], 0.55));

        self.draw_world();
        self.draw_hud();
        self.g.end();
    }

    fn camera(&self) -> (Mat4, Mat4, f32) {
        let b = &self.run.ball;
        let speed = b.speed().max(0.0);
        let shake = self.shake * self.shake;
        let jx = (self.t * 63.0).sin() * shake * 0.6;
        let jy = (self.t * 71.0).cos() * shake * 0.6;
        let back = 6.2 + speed * 0.04;
        let eye = vec3(self.cam.x + jx, self.cam_y + 2.8 + speed * 0.02 + jy, self.cam.z + back);
        let mut at = vec3(self.cam.x * 0.7 + b.p.x * 0.3, self.cam_y + 0.2, self.cam.z - 10.0);
        if let Some(end) = self.run.end {
            // the run is over: stay at the edge and watch the marble go
            let k = ((b.d() - end) / 20.0).clamp(0.0, 1.0);
            let ahead = vec3(b.p.x, b.p.y.max(self.cam_y - 12.0), b.p.z);
            at = at.lerp(ahead, k * 0.6);
        }
        let up = vec3(self.lean * 0.06, 1.0, 0.0).normalize();
        let fov = (62.0 + speed * 0.45).min(84.0).to_radians();
        (Mat4::look_at(eye, at, up), Mat4::perspective(fov, 640.0 / 480.0, 0.3, 320.0), speed)
    }

    fn draw_world(&mut self) {
        let (view, proj, _) = self.camera();
        let horizon = self.sky.2;
        let light = Light {
            dir: vec3(0.3, 0.8, 0.5).normalize(),
            color: [0.7, 0.7, 0.75],
            sky: [0.5, 0.45, 0.6],
            ground: [0.15, 0.1, 0.2],
            fog: horizon,
            fog_start: 45.0,
            fog_end: 210.0,
        };
        let g = &mut self.g;
        g.set_camera(view, proj, light);
        let d = self.run.ball.d();
        let visible: Vec<usize> = (0..self.run.track.chunks.len())
            .filter(|&i| {
                let c = &self.run.track.chunks[i];
                c.d0 < d + 230.0 && c.d0 + track::CHUNK as f32 * ROW > d - 12.0
            })
            .collect();
        g.pass(Pass::Unlit);
        g.model(&Mat4::IDENTITY);
        g.tex(0, &self.tex.tile, false);
        for &i in &visible {
            g.mesh(&self.run.track.chunks[i].tops);
        }
        g.tex(0, &self.tex.side, false);
        for &i in &visible {
            g.mesh(&self.run.track.chunks[i].sides);
        }

        // gems
        g.tex(0, &self.tex.white, true);
        for gem in self.run.track.gems.iter().filter(|x| !x.taken && -x.p.z < d + 200.0) {
            let bob = (self.t * 3.0 + gem.p.z).sin() * 0.15;
            g.model(&(Mat4::translate(gem.p + vec3(0.0, bob, 0.0)) * Mat4::rotate_y(self.t * 2.5)));
            g.mesh(&self.gem);
        }
        // tint the gems pink by drawing their glow
        g.pass(Pass::Add);
        g.model(&Mat4::IDENTITY);
        g.tex(0, &self.tex.glow, true);
        let (right, up) = (vec3(view.0[0][0], view.0[0][1], view.0[0][2]), vec3(view.0[1][0], view.0[1][1], view.0[1][2]));
        let mut quads: Vec<V> = Vec::new();
        for gem in self.run.track.gems.iter().filter(|x| !x.taken && -x.p.z < d + 160.0) {
            billboard(&mut quads, gem.p, right, up, 1.1, rgba(1.0, 0.35, 0.85, 0.9));
        }

        let lost = matches!(self.phase, Phase::Dead(_, Cause::Crash) | Phase::Results(Cause::Crash));
        let b = self.run.ball;
        // the marble's shadow on the tile below it
        if !lost {
            if let Some((gy, _, _)) = self.run.track.surface(b.p.x, b.d()) {
                let h = (b.p.y - ball::R - gy).max(0.0);
                if h < 8.0 {
                    let s = 0.55 + h * 0.08;
                    let a = 1.0 - h / 8.0;
                    let y = gy + 0.03;
                    let c = rgba(1.0, 1.0, 1.0, a);
                    let v = |x: f32, z: f32, u: f32, w: f32| V { p: [x, y, z], uv: [u, w], c, n: [0.0, 1.0, 0.0] };
                    let (x0, x1, z0, z1) = (b.p.x - s, b.p.x + s, b.p.z - s, b.p.z + s);
                    let sh = [v(x0, z0, 0.0, 0.0), v(x1, z0, 1.0, 0.0), v(x1, z1, 1.0, 1.0), v(x0, z0, 0.0, 0.0), v(x1, z1, 1.0, 1.0), v(x0, z1, 0.0, 1.0)];
                    g.pass(Pass::Mul);
                    g.model(&Mat4::IDENTITY);
                    g.tex(0, &self.tex.shadow, true);
                    g.tris(&sh);
                }
            }
            // the marble
            g.pass(Pass::Chrome);
            g.reflect(0.75);
            g.tex(0, &self.tex.marble, false);
            g.tex(1, &self.tex.env, true);
            let rot = Mat4::rotate_z(b.roll[1]) * Mat4::rotate_x(b.roll[0]);
            g.model(&(Mat4::translate(b.p) * rot));
            g.mesh(&self.marble);
            // a little glow under it when boosting
            if b.boost > 0.0 {
                billboard(&mut quads, b.p, right, up, 1.4, rgba(1.0, 0.85, 0.3, 0.6 * (b.boost / 1.6).min(1.0)));
            }
        }
        for p in &self.particles {
            let a = (p.life / p.max).clamp(0.0, 1.0);
            billboard(&mut quads, p.p, right, up, p.size, rgba(p.c[0], p.c[1], p.c[2], a));
        }
        if !quads.is_empty() {
            g.pass(Pass::Add);
            g.model(&Mat4::IDENTITY);
            g.tex(0, &self.tex.glow, true);
            g.tris(&quads);
        }
    }

    fn draw_hud(&mut self) {
        let g = &mut self.g;
        let f = &self.fonts;
        let white = rgba(1.0, 1.0, 1.0, 1.0);
        let dim = rgba(1.0, 1.0, 1.0, 0.65);
        let accent = { let c = self.sky.0; rgba(c[0], c[1], c[2], 1.0) };
        let r = &self.run;
        match self.phase {
            Phase::Title => {
                g.rect(0.0, 0.0, 640.0, 480.0, rgba(0.0, 0.0, 0.03, 0.25));
                g.text_shadow(&f.big, "ROLLOUT", 320.0, 150.0, 1.0, white, Align::Center);
                g.text_shadow(&f.hud, "ENDLESS DOWNHILL", 320.0, 188.0, 0.8, accent, Align::Center);
                if (self.t * 2.0).fract() < 0.65 {
                    g.text_shadow(&f.hud, "PRESS START", 320.0, 330.0, 1.0, white, Align::Center);
                }
                if self.best.runs > 0 {
                    g.text_shadow(&f.small, &format!("BEST  {}     FURTHEST  {} M     RUNS  {}", self.best.score, self.best.distance, self.best.runs), 320.0, 372.0, 1.0, dim, Align::Center);
                }
                g.text_shadow(&f.small, "STEER  STICK OR D-PAD      JUMP  I      PAUSE  START", 320.0, 440.0, 0.9, dim, Align::Center);
            }
            Phase::Count(t) => {
                self.hud_run(white, dim);
                let g = &mut self.g;
                let n = t.ceil() as u32;
                let s = 1.0 + (t.fract()) * 0.5;
                g.text_shadow(&self.fonts.big, &format!("{n}"), 320.0, 250.0, s, rgba(1.0, 1.0, 1.0, t.fract().min(1.0)), Align::Center);
            }
            Phase::Play => {
                self.hud_run(white, dim);
                let g = &mut self.g;
                let r = &self.run;
                if r.time < 0.8 {
                    g.text_shadow(&self.fonts.big, "GO!", 320.0, 250.0, 1.0 + r.time, rgba(1.0, 1.0, 1.0, 1.0 - r.time / 0.8), Align::Center);
                }
                if r.banner > 0.0 && r.zone > 0 {
                    let a = (r.banner.min(1.0) * 2.0).min(1.0);
                    let c = zone_colors(r.zone).0;
                    g.text_shadow(&self.fonts.hud, &format!("ZONE {}", r.zone + 1), 320.0, 150.0, 1.2, rgba(c[0], c[1], c[2], a), Align::Center);
                    g.text_shadow(&self.fonts.small, "FASTER", 320.0, 176.0, 1.0, rgba(1.0, 1.0, 1.0, a * 0.8), Align::Center);
                }
            }
            Phase::Pause(sel) => {
                self.hud_run(white, dim);
                let g = &mut self.g;
                g.rect(0.0, 0.0, 640.0, 480.0, rgba(0.0, 0.0, 0.05, 0.6));
                g.text_shadow(&self.fonts.big, "PAUSED", 320.0, 170.0, 0.8, white, Align::Center);
                for (i, item) in ["RESUME", "RESTART", "QUIT TO TITLE"].iter().enumerate() {
                    let on = i == sel;
                    let c = if on { accent } else { dim };
                    g.text_shadow(&self.fonts.hud, item, 320.0, 240.0 + i as f32 * 36.0, if on { 1.0 } else { 0.85 }, c, Align::Center);
                }
            }
            Phase::Dead(..) => self.hud_run(white, dim),
            Phase::Results(cause) => {
                g.rect(0.0, 0.0, 640.0, 480.0, rgba(0.0, 0.0, 0.04, 0.55));
                let head = match cause {
                    Cause::Crash => "SHATTERED",
                    Cause::Fell => "OFF THE EDGE",
                };
                g.text_shadow(&f.big, head, 320.0, 140.0, 0.8, white, Align::Center);
                let rows = [
                    ("DISTANCE", format!("{} M", r.distance())),
                    ("GEMS", format!("{}  x25", r.gems)),
                    ("SCORE", format!("{}", r.score())),
                    ("BEST", format!("{}", self.best.score)),
                ];
                for (i, (k, v)) in rows.iter().enumerate() {
                    let y = 200.0 + i as f32 * 34.0;
                    g.text_shadow(&f.hud, k, 200.0, y, 0.8, dim, Align::Left);
                    g.text_shadow(&f.hud, v, 440.0, y, 0.8, if i == 2 { accent } else { white }, Align::Right);
                }
                if self.new_best && (self.t * 3.0).fract() < 0.7 {
                    g.text_shadow(&f.hud, "NEW BEST!", 320.0, 356.0, 1.0, rgba(1.0, 0.85, 0.3, 1.0), Align::Center);
                }
                g.text_shadow(&f.small, "I  ROLL AGAIN        II  TITLE", 320.0, 420.0, 1.0, dim, Align::Center);
            }
        }
    }

    fn hud_run(&mut self, white: u32, dim: u32) {
        let g = &mut self.g;
        let f = &self.fonts;
        let r = &self.run;
        let d = r.distance();
        g.text_shadow(&f.big, &format!("{d}"), 320.0, 66.0, 0.75, white, Align::Center);
        g.text_shadow(&f.small, "METRES", 320.0, 86.0, 0.9, dim, Align::Center);
        g.text_shadow(&f.hud, &format!("{} KM/H", (r.ball.speed() * 3.6) as u32), 24.0, 450.0, 0.75, dim, Align::Left);
        g.text_shadow(&f.hud, &format!("GEMS {}", r.gems), 616.0, 40.0, 0.75, rgba(1.0, 0.5, 0.9, 1.0), Align::Right);
        if self.best.score > 0 {
            g.text_shadow(&f.small, &format!("BEST {}", self.best.score), 24.0, 40.0, 0.9, dim, Align::Left);
        }
    }
}

fn billboard(out: &mut Vec<V>, p: Vec3, right: Vec3, up: Vec3, s: f32, c: u32) {
    let (r, u) = (right * s, up * s);
    let v = |q: Vec3, uv: [f32; 2]| V { p: [q.x, q.y, q.z], uv, c, n: [0.0, 0.0, 1.0] };
    let (a, b, cc, d) = (p - r - u, p + r - u, p + r + u, p - r + u);
    out.extend_from_slice(&[v(a, [0.0, 1.0]), v(b, [1.0, 1.0]), v(cc, [1.0, 0.0]), v(a, [0.0, 1.0]), v(cc, [1.0, 0.0]), v(d, [0.0, 0.0])]);
}
