#![allow(dead_code)]
//! The renderer (shared with PIP): lit, chrome, unlit, additive and shadow passes over one
//! 36-byte vertex layout, meshes kept in RAM for the whole game, per-frame
//! arenas for things built every frame, and the 2D text and HUD helpers.

use tandem::cmd::{self, Builder};
use tandem::gpu::{Fifo, Program, Texture};
use tandem::math::{Mat4, Vec3};

/// Lit: hemisphere ambient (ground to sky by the normal's height) plus one
/// directional light. c0-3 MVP, c4 fog, c8-10 model rotation rows,
/// c12 light direction (towards the light), c13 (0, .5, 1, 0),
/// c14 light colour, c15 ground ambient, c16 sky ambient, c19 sky - ground.
const VS_LIT: &str = "vs.1
m4x4 r0, v0, c0
mov oPos, r0
mov oT0.xy, v1
dp3 r1.x, v3, c8
dp3 r1.y, v3, c9
dp3 r1.z, v3, c10
dp3 r2.x, r1, c12
max r2.x, r2.x, c13.x
mad r3.x, r1.y, c13.y, c13.y
mad r4, r3.x, c19, c15
mad r4, r2.x, c14, r4
mul oD0, r4, v2
mov oD0.w, v2.w
mad_sat oD1, r0.w, c4.x, c4.y";

/// c0 fog colour.
const PS_LIT: &str = "ps.1
texld r0, t0, s0
mul r0, r0, v0
lrp r0.xyz, v1.x, c0, r0";

/// Chrome: lit, plus a sphere map from the view-space normal.
/// c11 sphere map scale/offset, c17-18 view rotation rows.
const VS_CHROME: &str = "vs.1
m4x4 r0, v0, c0
mov oPos, r0
mov oT0.xy, v1
dp3 r1.x, v3, c8
dp3 r1.y, v3, c9
dp3 r1.z, v3, c10
dp3 r5.x, r1, c17
dp3 r5.y, r1, c18
mad oT1.xy, r5.xy, c11.xy, c11.zw
dp3 r2.x, r1, c12
max r2.x, r2.x, c13.x
mad r3.x, r1.y, c13.y, c13.y
mad r4, r3.x, c19, c15
mad r4, r2.x, c14, r4
mul oD0, r4, v2
mov oD0.w, v2.w
mad_sat oD1, r0.w, c4.x, c4.y";

/// c2.x reflectivity.
const PS_CHROME: &str = "ps.1
texld r0, t0, s0
texld r1, t1, s1
mul r0, r0, v0
mad r0.xyz, r1, c2.x, r0
lrp r0.xyz, v1.x, c0, r0";

/// Unlit: texture times vertex colour, fogged.
const VS_UNLIT: &str = "vs.1
m4x4 r0, v0, c0
mov oPos, r0
mov oT0.xy, v1
mov oD0, v2
mad_sat oD1, r0.w, c4.x, c4.y";

/// Additive glow, fading into the fog. c1 = 1.
const PS_ADD: &str = "ps.1
texld r0, t0, s0
mul r0, r0, v0
sub r1.w, c1, v1.x
mul r0.w, r0.w, r1.w";

/// Shadows multiply the frame: towards white with distance.
const PS_MUL: &str = "ps.1
texld r0, t0, s0
lrp r0.xyz, v0.w, r0, c1";

const PS_COLOR: &str = "ps.1
mov r0, v0";

/// Screen space: v0 in pixels. c0 = (2/640, -2/480, -1, 1), c1 = (0,0,0,1).
const VS_2D: &str = "vs.1
mov oPos, c1
mad oPos.xy, v0, c0, c0.zw
mov oT0.xy, v1
mov oD0, v2";

const PS_TEX: &str = "ps.1
texld r0, t0, s0
mul r0, r0, v0";

/// Back-face culling for closed lit meshes. Meshes wind counter-clockwise
/// seen from outside (y up), which is clockwise on the y-down screen.
const CULL: bool = true;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Pass {
    Lit,
    Chrome,
    Unlit,
    Add,
    Mul,
    Sky,
    Screen,
    ScreenColor,
}

struct Programs {
    vs_lit: Program,
    ps_lit: Program,
    vs_chrome: Program,
    ps_chrome: Program,
    vs_unlit: Program,
    ps_add: Program,
    ps_mul: Program,
    ps_color: Program,
    vs_2d: Program,
    ps_tex: Program,
}

pub fn load_texture(bytes: &[u8]) -> Option<Texture> {
    if bytes.get(..4)? != b"LPT1" {
        return None;
    }
    let mut r = common::Reader { b: bytes, i: 4 };
    let (format, lw, lh, pal) = (r.u32()?, r.u32()?, r.u32()?, r.u32()?);
    let mut palette = Vec::with_capacity(pal as usize);
    for _ in 0..pal {
        palette.push(r.u32()?);
    }
    let data = bytes.get(r.i..)?.to_vec();
    Some(Texture::raw(format, lw, lh, data, palette))
}

/// A vertex arena that never reallocates (the GPU reads it later).
struct Arena {
    buf: Vec<u8>,
    used: usize,
    fence: u32,
}

impl Arena {
    fn new(cap: usize) -> Arena {
        Arena { buf: vec![0; cap], used: 0, fence: 0 }
    }

    fn push(&mut self, bytes: &[u8]) -> Option<u32> {
        let at = (self.used + 31) & !31;
        if at + bytes.len() > self.buf.len() {
            return None;
        }
        self.buf[at..at + bytes.len()].copy_from_slice(bytes);
        self.used = at + bytes.len();
        Some(self.buf[at..].as_ptr() as u32)
    }
}

/// The one 3D vertex layout: position, uv, colour, normal (36 bytes).
#[derive(Clone, Copy, Default, Debug)]
#[repr(C)]
pub struct V {
    pub p: [f32; 3],
    pub uv: [f32; 2],
    pub c: u32,
    pub n: [f32; 3],
}

/// Screen vertices (24 bytes).
#[derive(Clone, Copy)]
#[repr(C)]
pub struct V2 {
    pub p: [f32; 3],
    pub uv: [f32; 2],
    pub c: u32,
}

pub fn as_bytes<T>(v: &[T]) -> &[u8] {
    unsafe { core::slice::from_raw_parts(v.as_ptr() as *const u8, core::mem::size_of_val(v)) }
}

pub fn rgba(r: f32, g: f32, b: f32, a: f32) -> u32 {
    let c = |x: f32| (x.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
    c(r) | c(g) << 8 | c(b) << 16 | c(a) << 24
}

pub fn rgb3(c: [f32; 3]) -> u32 {
    rgba(c[0], c[1], c[2], 1.0)
}

/// An indexed mesh kept in RAM while the game runs.
#[derive(Default)]
pub struct Mesh {
    pub v: Vec<V>,
    pub i: Vec<u16>,
}

impl Mesh {
    pub fn is_empty(&self) -> bool {
        self.i.is_empty()
    }

    /// Appends another mesh.
    pub fn add(&mut self, o: &Mesh) {
        let base = self.v.len() as u16;
        self.v.extend_from_slice(&o.v);
        self.i.extend(o.i.iter().map(|i| i + base));
    }

    /// Splits into meshes under the 16-bit index limit.
    pub fn fits(&self) -> bool {
        self.v.len() < 65_000
    }
}

pub struct Font {
    pub ascent: f32,
    pub tex: Texture,
    glyphs: Vec<[f32; 7]>,
}

impl Font {
    pub fn load(b: &[u8]) -> Option<Font> {
        if b.get(..4)? != b"LPF1" {
            return None;
        }
        let mut r = common::Reader { b, i: 4 };
        let _line = r.f32()?;
        let ascent = r.f32()?;
        let lw = r.u32()?;
        let lh = r.u32()?;
        let mut glyphs = Vec::with_capacity(95);
        for _ in 0..95 {
            let h16 = |r: &mut common::Reader| -> Option<f32> {
                let v = u16::from_le_bytes(r.b.get(r.i..r.i + 2)?.try_into().ok()?);
                r.i += 2;
                Some(v as f32)
            };
            let (x, y, w, h) = (h16(&mut r)?, h16(&mut r)?, h16(&mut r)?, h16(&mut r)?);
            glyphs.push([x, y, w, h, r.f32()?, r.f32()?, r.f32()?]);
        }
        let data = b.get(r.i..)?.to_vec();
        Some(Font { ascent, tex: Texture::raw(tandem::tex::ARGB4444, lw, lh, data, Vec::new()), glyphs })
    }

    pub fn width(&self, s: &str, scale: f32) -> f32 {
        s.bytes().map(|c| self.glyph(c)[6]).sum::<f32>() * scale
    }

    fn glyph(&self, c: u8) -> &[f32; 7] {
        let i = if (32..127).contains(&c) { c - 32 } else { b'?' - 32 };
        &self.glyphs[i as usize]
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Align {
    Left,
    Center,
    Right,
}

/// Scene lighting, set per area.
#[derive(Clone, Copy)]
pub struct Light {
    pub dir: Vec3,
    pub color: [f32; 3],
    pub sky: [f32; 3],
    pub ground: [f32; 3],
    pub fog: [f32; 3],
    pub fog_start: f32,
    pub fog_end: f32,
}

pub struct Gfx {
    pub fifo: Fifo,
    progs: Programs,
    arenas: [Arena; 2],
    cur: usize,
    pass: Option<Pass>,
    pub vp: Mat4,
    pub view: Mat4,
    light: Light,
    /// Set by the last `pass()` call: the pass and whether the frame
    /// constants (light, fog) are already loaded.
    consts_set: bool,
}

pub fn light_default() -> Light {
    Light {
        dir: Vec3 { x: 0.4, y: 0.8, z: 0.3 }.normalize(),
        color: [0.75, 0.72, 0.65],
        sky: [0.45, 0.55, 0.65],
        ground: [0.2, 0.28, 0.22],
        fog: [0.05, 0.12, 0.16],
        fog_start: 40.0,
        fog_end: 140.0,
    }
}

impl Gfx {
    pub fn new() -> Gfx {
        Gfx {
            fifo: Fifo::new(384 * 1024),
            progs: Programs {
                vs_lit: Program::assemble(VS_LIT),
                ps_lit: Program::assemble(PS_LIT),
                vs_chrome: Program::assemble(VS_CHROME),
                ps_chrome: Program::assemble(PS_CHROME),
                vs_unlit: Program::assemble(VS_UNLIT),
                ps_add: Program::assemble(PS_ADD),
                ps_mul: Program::assemble(PS_MUL),
                ps_color: Program::assemble(PS_COLOR),
                vs_2d: Program::assemble(VS_2D),
                ps_tex: Program::assemble(PS_TEX),
            },
            arenas: [Arena::new(1 << 20), Arena::new(1 << 20)],
            cur: 0,
            pass: None,
            vp: Mat4::IDENTITY,
            view: Mat4::IDENTITY,
            light: light_default(),
            consts_set: false,
        }
    }

    pub fn begin(&mut self) {
        self.cur ^= 1;
        let f = self.arenas[self.cur].fence;
        if f != 0 {
            self.fifo.wait(f);
        }
        self.arenas[self.cur].used = 0;
        self.pass = None;
        self.consts_set = false;
    }

    pub fn end(&mut self) {
        let f = self.fifo.fence();
        self.arenas[self.cur].fence = f;
        self.fifo.cmds.flip();
        self.fifo.submit();
    }

    pub fn b(&mut self) -> &mut Builder {
        &mut self.fifo.cmds
    }

    pub fn push<T>(&mut self, v: &[T]) -> Option<u32> {
        self.arenas[self.cur].push(as_bytes(v))
    }

    pub fn set_camera(&mut self, view: Mat4, proj: Mat4, light: Light) {
        self.view = view;
        self.vp = proj * view;
        self.light = light;
        self.consts_set = false;
    }

    pub fn fog_color(&self) -> [f32; 3] {
        self.light.fog
    }

    fn frame_consts(&mut self) {
        let l = self.light;
        let s = 1.0 / (l.fog_end - l.fog_start);
        let v = &self.view.0;
        let b = &mut self.fifo.cmds;
        b.vconst(4, &[[s, -l.fog_start * s, 0.0, 1.0]]);
        b.vconst(11, &[[0.5, -0.5, 0.5, 0.5], [l.dir.x, l.dir.y, l.dir.z, 0.0], [0.0, 0.5, 1.0, 0.0], [l.color[0], l.color[1], l.color[2], 1.0],
                       [l.ground[0], l.ground[1], l.ground[2], 1.0], [l.sky[0], l.sky[1], l.sky[2], 1.0],
                       [v[0][0], v[0][1], v[0][2], 0.0], [v[1][0], v[1][1], v[1][2], 0.0],
                       [l.sky[0] - l.ground[0], l.sky[1] - l.ground[1], l.sky[2] - l.ground[2], 0.0]]);
        b.pconst(0, &[[l.fog[0], l.fog[1], l.fog[2], 1.0], [1.0; 4], [0.8, 0.0, 0.0, 0.0]]);
        self.consts_set = true;
    }

    /// Binds a pass's programs and state.
    pub fn pass(&mut self, p: Pass) {
        if !self.consts_set && !matches!(p, Pass::Screen | Pass::ScreenColor) {
            self.frame_consts();
        }
        if self.pass == Some(p) {
            return;
        }
        let pr = &self.progs;
        let b = &mut self.fifo.cmds;
        let (vs, ps) = match p {
            Pass::Lit => (&pr.vs_lit, &pr.ps_lit),
            Pass::Chrome => (&pr.vs_chrome, &pr.ps_chrome),
            Pass::Unlit => (&pr.vs_unlit, &pr.ps_lit),
            Pass::Add => (&pr.vs_unlit, &pr.ps_add),
            Pass::Mul => (&pr.vs_unlit, &pr.ps_mul),
            Pass::Sky => (&pr.vs_unlit, &pr.ps_color),
            Pass::Screen => (&pr.vs_2d, &pr.ps_tex),
            Pass::ScreenColor => (&pr.vs_2d, &pr.ps_color),
        };
        b.vprog(vs.addr(), vs.len()).pprog(ps.addr(), ps.len());
        match p {
            Pass::Screen | Pass::ScreenColor => {
                b.vconst(0, &[[2.0 / 640.0, -2.0 / 480.0, -1.0, 1.0], [0.0, 0.0, 0.0, 1.0]]);
                b.vformat(24, &[(0, cmd::ATTR_F32X3, 0), (1, cmd::ATTR_F32X2, 12), (2, cmd::ATTR_U8X4N, 20)]);
                b.state(cmd::STATE_DEPTH_TEST, cmd::DEPTH_OFF).state(cmd::STATE_DEPTH_WRITE, 0).state(cmd::STATE_BLEND, cmd::BLEND_ALPHA);
                b.state(cmd::STATE_CULL, cmd::CULL_NONE);
                // the 3D passes need their constants again after this
                self.consts_set = false;
            }
            _ => {
                b.vformat(36, &[(0, cmd::ATTR_F32X3, 0), (1, cmd::ATTR_F32X2, 12), (2, cmd::ATTR_U8X4N, 20), (3, cmd::ATTR_F32X3, 24)]);
                let (test, write, blend) = match p {
                    Pass::Add => (cmd::DEPTH_LEQUAL, 0, cmd::BLEND_ADD),
                    Pass::Mul => (cmd::DEPTH_LEQUAL, 0, cmd::BLEND_MULTIPLY),
                    Pass::Sky => (cmd::DEPTH_OFF, 0, cmd::BLEND_OPAQUE),
                    _ => (cmd::DEPTH_LEQUAL, 1, cmd::BLEND_OPAQUE),
                };
                b.state(cmd::STATE_DEPTH_TEST, test).state(cmd::STATE_DEPTH_WRITE, write).state(cmd::STATE_BLEND, blend);
                b.state(cmd::STATE_CULL, if CULL && matches!(p, Pass::Lit | Pass::Chrome) { cmd::CULL_CW } else { cmd::CULL_NONE });
            }
        }
        self.pass = Some(p);
    }

    /// Sets the model transform (rotation and uniform scale plus translation).
    pub fn model(&mut self, m: &Mat4) {
        let mvp = self.vp * *m;
        let r = &m.0;
        // normals: rotation rows, scale removed
        let s = (r[0][0] * r[0][0] + r[1][0] * r[1][0] + r[2][0] * r[2][0]).sqrt().max(1e-6);
        let k = 1.0 / s;
        let b = &mut self.fifo.cmds;
        b.vconst(0, &mvp.rows());
        b.vconst(8, &[[r[0][0] * k, r[0][1] * k, r[0][2] * k, 0.0], [r[1][0] * k, r[1][1] * k, r[1][2] * k, 0.0], [r[2][0] * k, r[2][1] * k, r[2][2] * k, 0.0]]);
    }

    pub fn reflect(&mut self, amount: f32) {
        self.fifo.cmds.pconst(2, &[[amount, 0.0, 0.0, 0.0]]);
    }

    pub fn tex(&mut self, unit: u32, t: &Texture, clamp: bool) {
        let flags = cmd::TEX_BILINEAR | if clamp { cmd::TEX_CLAMP_U | cmd::TEX_CLAMP_V } else { 0 };
        t.bind(&mut self.fifo.cmds, unit, flags);
    }

    /// Draws a mesh kept in RAM (it must outlive the frame).
    pub fn mesh(&mut self, m: &Mesh) {
        if m.i.is_empty() {
            return;
        }
        self.fifo.cmds.draw_indexed(cmd::PRIM_TRIANGLES, m.v.as_ptr() as u32, m.i.as_ptr() as u32, m.i.len() as u32);
    }

    /// Draws triangles copied into this frame's arena.
    pub fn tris(&mut self, v: &[V]) {
        if v.is_empty() {
            return;
        }
        if let Some(a) = self.push(v) {
            self.fifo.cmds.draw(cmd::PRIM_TRIANGLES, a, v.len() as u32);
        }
    }

    fn tris2d(&mut self, v: &[V2]) {
        if v.is_empty() {
            return;
        }
        if let Some(a) = self.push(v) {
            self.fifo.cmds.draw(cmd::PRIM_TRIANGLES, a, v.len() as u32);
        }
    }

    pub fn quad2d(out: &mut Vec<V2>, x: f32, y: f32, w: f32, h: f32, uv0: [f32; 2], uv1: [f32; 2], c: u32) {
        let v = |px: f32, py: f32, u: f32, vv: f32| V2 { p: [px, py, 0.0], uv: [u, vv], c };
        out.extend_from_slice(&[
            v(x, y, uv0[0], uv0[1]),
            v(x + w, y, uv1[0], uv0[1]),
            v(x + w, y + h, uv1[0], uv1[1]),
            v(x, y, uv0[0], uv0[1]),
            v(x + w, y + h, uv1[0], uv1[1]),
            v(x, y + h, uv0[0], uv1[1]),
        ]);
    }

    /// A vertical gradient across the screen, from `c0` at `y0` to `c1` at `y1`.
    pub fn gradient(&mut self, y0: f32, y1: f32, c0: u32, c1: u32) {
        let v = |x: f32, y: f32, c: u32| V2 { p: [x, y, 0.0], uv: [0.0, 0.0], c };
        let t = [v(0.0, y0, c0), v(640.0, y0, c0), v(640.0, y1, c1), v(0.0, y0, c0), v(640.0, y1, c1), v(0.0, y1, c1)];
        self.pass(Pass::ScreenColor);
        self.tris2d(&t);
    }

    pub fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, c: u32) {
        let mut v = Vec::with_capacity(6);
        Self::quad2d(&mut v, x, y, w, h, [0.0; 2], [0.0; 2], c);
        self.pass(Pass::ScreenColor);
        self.tris2d(&v);
    }

    /// A textured screen rectangle.
    pub fn image(&mut self, t: &Texture, x: f32, y: f32, w: f32, h: f32, uv0: [f32; 2], uv1: [f32; 2], c: u32) {
        let mut v = Vec::with_capacity(6);
        Self::quad2d(&mut v, x, y, w, h, uv0, uv1, c);
        self.pass(Pass::Screen);
        self.tex(0, t, true);
        self.tris2d(&v);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn text(&mut self, font: &Font, s: &str, x: f32, y: f32, scale: f32, c: u32, align: Align) {
        let w = font.width(s, scale);
        let mut pen = match align {
            Align::Left => x,
            Align::Center => x - w * 0.5,
            Align::Right => x - w,
        };
        let (tw, th) = ((1u32 << font.tex.lw) as f32, (1u32 << font.tex.lh) as f32);
        let mut v = Vec::with_capacity(s.len() * 6);
        for ch in s.bytes() {
            let g = *font.glyph(ch);
            if g[2] > 0.0 {
                let gx = pen + g[4] * scale;
                let gy = y - font.ascent * scale + g[5] * scale;
                Self::quad2d(&mut v, gx, gy, g[2] * scale, g[3] * scale, [g[0] / tw, g[1] / th], [(g[0] + g[2]) / tw, (g[1] + g[3]) / th], c);
            }
            pen += g[6] * scale;
        }
        self.pass(Pass::Screen);
        self.tex(0, &font.tex, true);
        self.tris2d(&v);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn text_shadow(&mut self, font: &Font, s: &str, x: f32, y: f32, scale: f32, c: u32, align: Align) {
        let a = (c >> 24) as f32 / 255.0;
        self.text(font, s, x + 2.0, y + 2.0, scale, rgba(0.0, 0.02, 0.05, 0.6 * a), align);
        self.text(font, s, x, y, scale, c, align);
    }
}
