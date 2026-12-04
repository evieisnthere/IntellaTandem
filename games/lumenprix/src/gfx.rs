//! Lumen Prix's renderer: shader programs, textures from disc, per-frame
//! vertex arenas (double-buffered and fenced, since the GPU reads them
//! later), text, and the state helpers every pass uses.

use tandem::cmd::{self, Builder};
use tandem::gpu::{Fifo, Program, Texture};
use tandem::math::Mat4;

/// World geometry: transform, texture, vertex colour, distance fog in oD1.
/// c0-3 view-projection, c4 fog (scale, offset), c5 uv scroll.
const VS_WORLD: &str = "vs.1
m4x4 r0, v0, c0
mov oPos, r0
add oT0.xy, v1, c5
mov oD0, v2
mad_sat oD1, r0.w, c4.x, c4.y";

/// c0 fog colour.
const PS_WORLD: &str = "ps.1
texld r0, t0, s0
mul r0, r0, v0
lrp r0.xyz, v1.x, c0, r0";

/// Additive glow, fading out into the fog. c1 = 1.
const PS_ADD: &str = "ps.1
texld r0, t0, s0
mul r0, r0, v0
sub r1.w, c1, v1.x
mul r0.w, r0.w, r1.w";

/// Untextured, vertex colour only (the sky).
const PS_COLOR: &str = "ps.1
mov r0, v0";

/// The craft: livery, a chrome sphere map from the view-space normal, sun
/// lighting and fog. c0-3 model-view-projection, c4 fog, c8-10 model-view
/// rotation rows, c11 sphere map scale/offset, c12 light direction (model
/// space), c13 zero, c14 light colour, c15 ambient.
const VS_CRAFT: &str = "vs.1
m4x4 r0, v0, c0
mov oPos, r0
mov oT0.xy, v1
dp3 r1.x, v3, c8
dp3 r1.y, v3, c9
mad oT1.xy, r1.xy, c11.xy, c11.zw
dp3 r2.x, v3, c12
max r2.x, r2.x, c13.x
mad r2, r2.x, c14, c15
mul oD0, r2, v2
mov oD0.w, v2.w
mad_sat oD1, r0.w, c4.x, c4.y";

/// c0 fog colour, c2.x reflectivity.
const PS_CRAFT: &str = "ps.1
texld r0, t0, s0
texld r1, t1, s1
mul r0, r0, v0
mad r0.xyz, r1, c2.x, r0
lrp r0.xyz, v1.x, c0, r0";

/// Screen space: v0 in pixels. c0 = (2/640, -2/480, -1, 1), c1 = (0,0,0,1).
const VS_2D: &str = "vs.1
mov oPos, c1
mad oPos.xy, v0, c0, c0.zw
mov oT0.xy, v1
mov oD0, v2";

const PS_TEX: &str = "ps.1
texld r0, t0, s0
mul r0, r0, v0";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Pass {
    World,
    Add,
    Color,
    Craft,
    Screen,
    ScreenColor,
}

pub struct Programs {
    vs_world: Program,
    ps_world: Program,
    ps_add: Program,
    ps_color: Program,
    vs_craft: Program,
    ps_craft: Program,
    vs_2d: Program,
    ps_tex: Program,
}

impl Programs {
    pub fn new() -> Programs {
        Programs {
            vs_world: Program::assemble(VS_WORLD),
            ps_world: Program::assemble(PS_WORLD),
            ps_add: Program::assemble(PS_ADD),
            ps_color: Program::assemble(PS_COLOR),
            vs_craft: Program::assemble(VS_CRAFT),
            ps_craft: Program::assemble(PS_CRAFT),
            vs_2d: Program::assemble(VS_2D),
            ps_tex: Program::assemble(PS_TEX),
        }
    }
}

/// A texture loaded from the disc's "LPT1" files.
pub fn load_texture(bytes: &[u8]) -> Option<Texture> {
    let mut r = common::Reader { b: bytes, i: 0 };
    if bytes.get(..4)? != b"LPT1" {
        return None;
    }
    r.i = 4;
    let (format, lw, lh, pal) = (r.u32()?, r.u32()?, r.u32()?, r.u32()?);
    let mut palette = Vec::with_capacity(pal as usize);
    for _ in 0..pal {
        palette.push(r.u32()?);
    }
    let data = bytes.get(r.i..)?.to_vec();
    Some(Texture::raw(format, lw, lh, data, palette))
}

/// A vertex arena that never reallocates: data handed to the GPU must stay
/// where it is until the GPU has read it.
pub struct Arena {
    buf: Vec<u8>,
    used: usize,
    fence: u32,
}

impl Arena {
    fn new(cap: usize) -> Arena {
        Arena { buf: vec![0; cap], used: 0, fence: 0 }
    }

    /// Copies bytes in (4-aligned) and returns their address, or None if full.
    pub fn push(&mut self, bytes: &[u8]) -> Option<u32> {
        let at = (self.used + 31) & !31;
        if at + bytes.len() > self.buf.len() {
            return None;
        }
        self.buf[at..at + bytes.len()].copy_from_slice(bytes);
        self.used = at + bytes.len();
        Some(self.buf[at..].as_ptr() as u32)
    }
}

/// Vertex layout for world geometry and sprites: pos, uv, colour (24 bytes).
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Vtx {
    pub p: [f32; 3],
    pub uv: [f32; 2],
    pub c: u32,
}

/// Craft vertices add a normal (36 bytes).
#[derive(Clone, Copy)]
#[repr(C)]
pub struct CVtx {
    pub p: [f32; 3],
    pub uv: [f32; 2],
    pub c: u32,
    pub n: [f32; 3],
}

pub fn as_bytes<T>(v: &[T]) -> &[u8] {
    unsafe { core::slice::from_raw_parts(v.as_ptr() as *const u8, core::mem::size_of_val(v)) }
}

pub fn rgba(r: f32, g: f32, b: f32, a: f32) -> u32 {
    let c = |x: f32| (x.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
    c(r) | c(g) << 8 | c(b) << 16 | c(a) << 24
}

pub struct Font {
    #[allow(dead_code)]
    pub line: f32,
    pub ascent: f32,
    pub tex: Texture,
    /// x, y, w, h, x offset, y offset, advance
    glyphs: Vec<[f32; 7]>,
}

impl Font {
    pub fn load(b: &[u8]) -> Option<Font> {
        if b.get(..4)? != b"LPF1" {
            return None;
        }
        let mut r = common::Reader { b, i: 4 };
        let line = r.f32()?;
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
        Some(Font { line, ascent, tex: Texture::raw(tandem::tex::ARGB4444, lw, lh, data, Vec::new()), glyphs })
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

pub struct Gfx {
    pub fifo: Fifo,
    progs: Programs,
    arenas: [Arena; 2],
    cur: usize,
    pub fog_color: [f32; 4],
    pub fog: [f32; 4],
    pass: Option<Pass>,
    pub frame_fence: u32,
}

impl Gfx {
    pub fn new() -> Gfx {
        Gfx {
            fifo: Fifo::new(256 * 1024),
            progs: Programs::new(),
            arenas: [Arena::new(1 << 20), Arena::new(1 << 20)],
            cur: 0,
            fog_color: [0.55, 0.42, 0.5, 1.0],
            fog: [0.0, 0.0, 0.0, 0.0],
            pass: None,
            frame_fence: 0,
        }
    }

    /// Starts a frame: switches to the arena the GPU finished with.
    pub fn begin(&mut self) {
        self.cur ^= 1;
        let f = self.arenas[self.cur].fence;
        if f != 0 {
            self.fifo.wait(f);
        }
        self.arenas[self.cur].used = 0;
        self.pass = None;
    }

    /// Ends the frame: fence, flip, send.
    pub fn end(&mut self) {
        let f = self.fifo.fence();
        self.arenas[self.cur].fence = f;
        self.frame_fence = f;
        self.fifo.cmds.flip();
        self.fifo.submit();
    }

    pub fn b(&mut self) -> &mut Builder {
        &mut self.fifo.cmds
    }

    pub fn push<T>(&mut self, v: &[T]) -> Option<u32> {
        self.arenas[self.cur].push(as_bytes(v))
    }

    /// Sets fog from distances (start, end).
    pub fn set_fog(&mut self, start: f32, end: f32) {
        let s = 1.0 / (end - start);
        self.fog = [s, -start * s, 0.0, 1.0];
    }

    /// Binds the programs and constant state for a pass.
    pub fn pass(&mut self, p: Pass, view_proj: &Mat4) {
        let fog = self.fog;
        let fogc = self.fog_color;
        let pr = &self.progs;
        let b = &mut self.fifo.cmds;
        let (vs, ps) = match p {
            Pass::World => (&pr.vs_world, &pr.ps_world),
            Pass::Add => (&pr.vs_world, &pr.ps_add),
            Pass::Color => (&pr.vs_world, &pr.ps_color),
            Pass::Craft => (&pr.vs_craft, &pr.ps_craft),
            Pass::Screen => (&pr.vs_2d, &pr.ps_tex),
            Pass::ScreenColor => (&pr.vs_2d, &pr.ps_color),
        };
        if self.pass != Some(p) {
            b.vprog(vs.addr(), vs.len()).pprog(ps.addr(), ps.len());
        }
        match p {
            Pass::Screen | Pass::ScreenColor => {
                b.vconst(0, &[[2.0 / 640.0, -2.0 / 480.0, -1.0, 1.0], [0.0, 0.0, 0.0, 1.0]]);
                b.vformat(24, &[(0, cmd::ATTR_F32X3, 0), (1, cmd::ATTR_F32X2, 12), (2, cmd::ATTR_U8X4N, 20)]);
                b.state(cmd::STATE_DEPTH_TEST, cmd::DEPTH_OFF).state(cmd::STATE_DEPTH_WRITE, 0).state(cmd::STATE_BLEND, cmd::BLEND_ALPHA);
            }
            Pass::Craft => {
                b.vconst(4, &[fog]);
                b.pconst(0, &[fogc, [1.0; 4]]);
                b.vformat(36, &[(0, cmd::ATTR_F32X3, 0), (1, cmd::ATTR_F32X2, 12), (2, cmd::ATTR_U8X4N, 20), (3, cmd::ATTR_F32X3, 24)]);
                b.state(cmd::STATE_DEPTH_TEST, cmd::DEPTH_LEQUAL).state(cmd::STATE_DEPTH_WRITE, 1).state(cmd::STATE_BLEND, cmd::BLEND_OPAQUE);
            }
            _ => {
                b.vconst(0, &view_proj.rows());
                b.vconst(4, &[fog, [0.0; 4]]);
                b.pconst(0, &[fogc, [1.0; 4]]);
                b.vformat(24, &[(0, cmd::ATTR_F32X3, 0), (1, cmd::ATTR_F32X2, 12), (2, cmd::ATTR_U8X4N, 20)]);
                let add = p == Pass::Add;
                b.state(cmd::STATE_DEPTH_TEST, cmd::DEPTH_LEQUAL)
                    .state(cmd::STATE_DEPTH_WRITE, (!add) as u32)
                    .state(cmd::STATE_BLEND, if add { cmd::BLEND_ADD } else { cmd::BLEND_OPAQUE });
            }
        }
        self.pass = Some(p);
    }

    pub fn scroll(&mut self, u: f32, v: f32) {
        self.fifo.cmds.vconst(5, &[[u, v, 0.0, 0.0]]);
    }

    /// Draws triangles from vertices copied into this frame's arena.
    pub fn tris(&mut self, v: &[Vtx]) {
        if v.is_empty() {
            return;
        }
        if let Some(a) = self.push(v) {
            self.fifo.cmds.draw(cmd::PRIM_TRIANGLES, a, v.len() as u32);
        }
    }

    /// A screen rectangle in pixels with a texture region (uv0..uv1).
    pub fn quad2d(&mut self, out: &mut Vec<Vtx>, x: f32, y: f32, w: f32, h: f32, uv0: [f32; 2], uv1: [f32; 2], c: u32) {
        let v = |px: f32, py: f32, u: f32, vv: f32| Vtx { p: [px, py, 0.0], uv: [u, vv], c };
        out.extend_from_slice(&[
            v(x, y, uv0[0], uv0[1]),
            v(x + w, y, uv1[0], uv0[1]),
            v(x + w, y + h, uv1[0], uv1[1]),
            v(x, y, uv0[0], uv0[1]),
            v(x + w, y + h, uv1[0], uv1[1]),
            v(x, y + h, uv0[0], uv1[1]),
        ]);
    }

    /// Solid screen rectangles (no texture).
    pub fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, c: u32) {
        let mut v = Vec::with_capacity(6);
        self.quad2d(&mut v, x, y, w, h, [0.0; 2], [0.0; 2], c);
        self.pass(Pass::ScreenColor, &Mat4::IDENTITY);
        self.tris(&v);
    }

    /// Text at (x, baseline y), `scale` times the baked size.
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
                self.quad2d(&mut v, gx, gy, g[2] * scale, g[3] * scale, [g[0] / tw, g[1] / th], [(g[0] + g[2]) / tw, (g[1] + g[3]) / th], c);
            }
            pen += g[6] * scale;
        }
        self.pass(Pass::Screen, &Mat4::IDENTITY);
        font.tex.bind(&mut self.fifo.cmds, 0, cmd::TEX_BILINEAR | cmd::TEX_CLAMP_U | cmd::TEX_CLAMP_V);
        self.tris(&v);
    }

    /// Text with a soft drop shadow.
    #[allow(clippy::too_many_arguments)]
    pub fn text_shadow(&mut self, font: &Font, s: &str, x: f32, y: f32, scale: f32, c: u32, align: Align) {
        let a = (c >> 24) as f32 / 255.0;
        self.text(font, s, x + 2.0, y + 2.0, scale, rgba(0.0, 0.0, 0.05, 0.55 * a), align);
        self.text(font, s, x, y, scale, c, align);
    }
}
