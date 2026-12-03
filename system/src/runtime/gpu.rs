//! Lumen, the Tandem's GPU.
//!
//! The game writes commands into a ring in its RAM and moves the put pointer.
//! The GPU reads them from RAM when its own clock reaches them, so a game
//! that overwrites commands the GPU hasn't read yet gets a corrupted frame.
//! Rendering itself is a software rasterizer that runs the console's vertex
//! and pixel programs, with Lumen's limits: 12-bit pixel arithmetic, swizzled
//! textures, 4 pixel pipelines and 2 vertex units at 250 MHz. Every command
//! costs GPU time, measured in CPU cycles (one GPU cycle is four).

use std::collections::HashMap;
use std::sync::Arc;

use lumen::cmd;
use lumen::hw;
use lumen::shader::{fixed12, File, Instr, Op, Program, Stage};
use lumen::tex;

const W: usize = hw::WIDTH as usize;
const H: usize = hw::HEIGHT as usize;

/// GPU cycles → CPU cycles.
const GPU_TO_CPU: u64 = hw::CPU_HZ / hw::GPU_HZ;

#[derive(Default, Clone, Copy)]
pub struct Stats {
    /// GPU busy time this frame, in CPU cycles.
    pub busy: u64,
    pub triangles: u64,
    pub pixels: u64,
    pub draws: u64,
}

#[derive(Clone, Copy, Default)]
struct TexState {
    addr: u32,
    format: u32,
    lw: u32,
    lh: u32,
    flags: u32,
    palette: u32,
}

#[derive(Clone, Copy, Default)]
struct Attr {
    slot: u32,
    ty: u32,
    offset: u32,
}

struct Surface {
    w: usize,
    h: usize,
    color: Vec<u32>,
    depth: Vec<f32>,
}

impl Surface {
    fn new(w: usize, h: usize) -> Surface {
        Surface { w, h, color: vec![0xFF00_0000; w * h], depth: vec![1.0; w * h] }
    }
}

pub struct Gpu {
    pub ring_addr: u32,
    pub ring_size: u32,
    pub get: u32,
    pub put: u32,
    pub fence: u32,
    /// GPU time, in CPU cycles since the start of the current frame.
    pub clock: u64,
    /// Bandwidth contention: costs are multiplied by this while the Conduit
    /// is streaming.
    pub contention: f32,

    vprog: Option<Arc<Program>>,
    pprog: Option<Arc<Program>>,
    prog_cache: HashMap<(u32, u32, u64), Arc<Program>>,
    vconst: [[f32; 4]; 96],
    pconst: [[f32; 4]; 8],
    tex: [TexState; 4],
    blend: u32,
    depth_test: u32,
    depth_write: bool,
    cull: u32,
    alpha_ref: u32,
    color_write: bool,
    stride: u32,
    attrs: Vec<Attr>,
    viewport: [i32; 4],
    scissor: [i32; 4],

    display: Surface,
    /// The image being shown.
    pub front: Vec<u32>,
    target: Option<(u32, Surface)>,
    /// Number of flips so far.
    pub flips: u64,

    pub stats: Stats,
    pub errors: u64,
    pub last_error: Option<String>,
    threads: usize,
}

fn rd(mem: &[u8], addr: u32) -> u32 {
    let a = addr as usize;
    match mem.get(a..a + 4) {
        Some(b) => u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
        None => 0,
    }
}

fn rdf(mem: &[u8], addr: u32) -> f32 {
    f32::from_bits(rd(mem, addr))
}

impl Gpu {
    pub fn new() -> Gpu {
        let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2).clamp(1, 8);
        Gpu {
            ring_addr: 0,
            ring_size: 0,
            get: 0,
            put: 0,
            fence: 0,
            clock: 0,
            contention: 1.0,
            vprog: None,
            pprog: None,
            prog_cache: HashMap::new(),
            vconst: [[0.0; 4]; 96],
            pconst: [[0.0; 4]; 8],
            tex: [TexState::default(); 4],
            blend: cmd::BLEND_OPAQUE,
            depth_test: cmd::DEPTH_OFF,
            depth_write: false,
            cull: cmd::CULL_NONE,
            alpha_ref: 0,
            color_write: true,
            stride: 0,
            attrs: Vec::new(),
            viewport: [0, 0, W as i32, H as i32],
            scissor: [0, 0, W as i32, H as i32],
            display: Surface::new(W, H),
            front: vec![0xFF00_0000; W * H],
            target: None,
            flips: 0,
            stats: Stats::default(),
            errors: 0,
            last_error: None,
            threads,
        }
    }

    fn error(&mut self, e: impl Into<String>) {
        self.errors += 1;
        self.last_error = Some(e.into());
    }

    pub fn init_ring(&mut self, addr: u32, size: u32) -> bool {
        if size < 64 || size > hw::FIFO_MAX || addr % 4 != 0 || size % 4 != 0 {
            return false;
        }
        self.ring_addr = addr;
        self.ring_size = size;
        self.get = 0;
        self.put = 0;
        true
    }

    pub fn idle(&self) -> bool {
        self.get == self.put
    }

    /// Runs commands until the ring is empty or the GPU clock passes `until`.
    pub fn run(&mut self, mem: &mut [u8], until: u64) {
        let mut guard = 0;
        while self.get != self.put && self.clock < until && self.ring_size > 0 {
            guard += 1;
            if guard > 1_000_000 {
                break;
            }
            let base = self.ring_addr;
            let size = self.ring_size;
            let at = |off: u32| base + (off % size);
            let head = rd(mem, at(self.get));
            let op = head & 0xFF;
            let len = (head >> 8) & 0xFFFF;
            if len >= size / 4 {
                self.error(format!("FIFO: bad command 0x{:08x} at {}", head, self.get));
                self.get = (self.get + 4) % size;
                continue;
            }
            let payload: Vec<u32> = (0..len).map(|k| rd(mem, at(self.get + 4 + k * 4))).collect();
            let next = (self.get + 4 + len * 4) % size;
            self.get = next;
            let cost = self.execute(mem, op, &payload);
            self.clock += ((cost * GPU_TO_CPU) as f32 * self.contention) as u64;
        }
    }

    /// Executes one command; returns its cost in GPU cycles.
    fn execute(&mut self, mem: &mut [u8], op: u32, p: &[u32]) -> u64 {
        let arg = |i: usize| p.get(i).copied().unwrap_or(0);
        match op {
            cmd::NOP => 1,
            cmd::CLEAR => {
                let flags = arg(0);
                let color = arg(1);
                let depth = f32::from_bits(arg(2));
                let s = self.surface();
                let n = s.color.len();
                if flags & cmd::CLEAR_COLOR != 0 {
                    s.color.fill(color);
                }
                if flags & cmd::CLEAR_DEPTH != 0 {
                    s.depth.fill(depth);
                }
                self.write_back(mem);
                // fast clear: 8 pixels per clock per pipe pair
                8 + n as u64 / 16
            }
            cmd::VIEWPORT => {
                self.viewport = [arg(0) as i32, arg(1) as i32, arg(2) as i32, arg(3) as i32];
                1
            }
            cmd::SCISSOR => {
                self.scissor = [arg(0) as i32, arg(1) as i32, arg(2) as i32, arg(3) as i32];
                1
            }
            cmd::VPROG | cmd::PPROG => {
                let (addr, words) = (arg(0), arg(1).min(4096));
                let code: Vec<u32> = (0..words).map(|k| rd(mem, addr + k * 4)).collect();
                let hash = code.iter().fold(0xcbf29ce484222325u64, |h, &w| (h ^ w as u64).wrapping_mul(0x100000001b3));
                let key = (addr, words, hash);
                let prog = match self.prog_cache.get(&key) {
                    Some(p) => Some(p.clone()),
                    None => match Program::decode(&code) {
                        Ok(p) => {
                            let p = Arc::new(p);
                            if self.prog_cache.len() > 256 {
                                self.prog_cache.clear();
                            }
                            self.prog_cache.insert(key, p.clone());
                            Some(p)
                        }
                        Err(e) => {
                            self.error(format!("shader: {}", e));
                            None
                        }
                    },
                };
                let want = if op == cmd::VPROG { Stage::Vertex } else { Stage::Pixel };
                let prog = prog.filter(|p| p.stage == want);
                if op == cmd::VPROG {
                    self.vprog = prog;
                } else {
                    self.pprog = prog;
                }
                // uploading microcode: one word per clock
                4 + words as u64
            }
            cmd::VCONST | cmd::PCONST => {
                let first = arg(0) as usize;
                let n = p.len().saturating_sub(1) / 4;
                let table: &mut [[f32; 4]] = if op == cmd::VCONST { &mut self.vconst } else { &mut self.pconst };
                for k in 0..n {
                    if let Some(c) = table.get_mut(first + k) {
                        for j in 0..4 {
                            c[j] = f32::from_bits(p[1 + k * 4 + j]);
                        }
                    }
                }
                1 + n as u64
            }
            cmd::TEXTURE => {
                let unit = arg(0) as usize;
                if unit < 4 {
                    let size = arg(3);
                    self.tex[unit] = TexState {
                        addr: arg(1),
                        format: arg(2),
                        lw: (size & 0xFF).min(tex::MAX_LOG2),
                        lh: ((size >> 8) & 0xFF).min(tex::MAX_LOG2),
                        flags: arg(4),
                        palette: arg(5),
                    };
                }
                2
            }
            cmd::STATE => {
                let v = arg(1);
                match arg(0) {
                    cmd::STATE_BLEND => self.blend = v,
                    cmd::STATE_DEPTH_TEST => self.depth_test = v,
                    cmd::STATE_DEPTH_WRITE => self.depth_write = v != 0,
                    cmd::STATE_CULL => self.cull = v,
                    cmd::STATE_ALPHA_REF => self.alpha_ref = v.min(255),
                    cmd::STATE_COLOR_WRITE => self.color_write = v != 0,
                    _ => {}
                }
                1
            }
            cmd::VFORMAT => {
                self.stride = arg(0);
                self.attrs = p
                    .iter()
                    .skip(1)
                    .take(8)
                    .map(|&w| Attr { slot: w & 0xFF, ty: (w >> 8) & 0xFF, offset: w >> 16 })
                    .collect();
                1
            }
            cmd::DRAW => {
                let (prim, vaddr, count) = (arg(0), arg(1), arg(2).min(1 << 20));
                let idx: Vec<u32> = (0..count).collect();
                self.draw(mem, prim, vaddr, &idx)
            }
            cmd::DRAW_INDEXED => {
                let (prim, vaddr, iaddr, count) = (arg(0), arg(1), arg(2), arg(3).min(1 << 20));
                let idx: Vec<u32> = (0..count)
                    .map(|k| {
                        let a = (iaddr + k * 2) as usize;
                        mem.get(a..a + 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as u32).unwrap_or(0)
                    })
                    .collect();
                // index fetch
                count as u64 / 4 + self.draw(mem, prim, vaddr, &idx)
            }
            cmd::FLIP => {
                if self.target.is_some() {
                    self.write_back(mem);
                    self.target = None;
                }
                std::mem::swap(&mut self.front, &mut self.display.color);
                self.flips += 1;
                1
            }
            cmd::JUMP => {
                self.get = arg(0) % self.ring_size.max(4) & !3;
                1
            }
            cmd::FENCE => {
                self.fence = arg(0);
                1
            }
            cmd::TARGET => {
                self.write_back(mem);
                let addr = arg(0);
                if addr == 0 {
                    self.target = None;
                } else {
                    let lw = (arg(1) & 0xFF).min(tex::TARGET_MAX_LOG2);
                    let lh = ((arg(1) >> 8) & 0xFF).min(tex::TARGET_MAX_LOG2);
                    let (w, h) = (1usize << lw, 1usize << lh);
                    let mut s = Surface::new(w, h);
                    for (i, c) in s.color.iter_mut().enumerate() {
                        *c = rd(mem, addr + i as u32 * 4);
                    }
                    self.target = Some((addr, s));
                }
                // the viewport follows the target
                let (w, h) = { let s = self.surface(); (s.w as i32, s.h as i32) };
                self.viewport = [0, 0, w, h];
                self.scissor = [0, 0, w, h];
                4
            }
            _ => {
                self.error(format!("FIFO: unknown command 0x{:02x}", op));
                1
            }
        }
    }

    fn surface(&mut self) -> &mut Surface {
        match &mut self.target {
            Some((_, s)) => s,
            None => &mut self.display,
        }
    }

    /// Copies a render target back into RAM.
    fn write_back(&mut self, mem: &mut [u8]) {
        if let Some((addr, s)) = &self.target {
            let a = *addr as usize;
            let bytes = s.color.len() * 4;
            if let Some(dst) = mem.get_mut(a..a + bytes) {
                for (i, c) in s.color.iter().enumerate() {
                    dst[i * 4..i * 4 + 4].copy_from_slice(&c.to_le_bytes());
                }
            }
        }
    }

    fn fetch_vertex(&self, mem: &[u8], vaddr: u32, i: u32) -> [[f32; 4]; 8] {
        let mut v = [[0.0, 0.0, 0.0, 1.0]; 8];
        let base = vaddr.wrapping_add(i.wrapping_mul(self.stride));
        for a in &self.attrs {
            let s = (a.slot & 7) as usize;
            let at = base.wrapping_add(a.offset);
            match a.ty {
                cmd::ATTR_F32X1..=cmd::ATTR_F32X4 => {
                    for k in 0..=(a.ty as usize) {
                        v[s][k] = rdf(mem, at + k as u32 * 4);
                    }
                }
                cmd::ATTR_U8X4N => {
                    let w = rd(mem, at);
                    for k in 0..4 {
                        v[s][k] = ((w >> (k * 8)) & 0xFF) as f32 / 255.0;
                    }
                }
                cmd::ATTR_S16X2N | cmd::ATTR_S16X4N => {
                    let n = if a.ty == cmd::ATTR_S16X2N { 2 } else { 4 };
                    for k in 0..n {
                        let w = rd(mem, at + (k as u32 / 2) * 4);
                        let h = if k % 2 == 0 { w as u16 } else { (w >> 16) as u16 } as i16;
                        v[s][k] = (h as f32 / 32767.0).max(-1.0);
                    }
                }
                _ => {}
            }
        }
        v
    }

    fn draw(&mut self, mem: &mut [u8], prim: u32, vaddr: u32, idx: &[u32]) -> u64 {
        let (Some(vp), Some(pp)) = (self.vprog.clone(), self.pprog.clone()) else {
            self.error("draw without vertex and pixel programs");
            return 4;
        };
        self.stats.draws += 1;
        // Vertex stage, with a small post-transform cache.
        let mut cache: HashMap<u32, usize> = HashMap::new();
        let mut verts: Vec<VOut> = Vec::new();
        let mut order: Vec<usize> = Vec::with_capacity(idx.len());
        for &i in idx {
            let slot = *cache.entry(i).or_insert_with(|| {
                let input = self.fetch_vertex(mem, vaddr, i);
                verts.push(run_vertex(&vp.code, &input, &self.vconst));
                verts.len() - 1
            });
            order.push(slot);
        }
        let vcost = (verts.len() as u64 * vp.code.len().max(1) as u64) / hw::VERTEX_UNITS + 8;

        // Triangles.
        let mut tris: Vec<[usize; 3]> = Vec::new();
        if prim == cmd::PRIM_STRIP {
            for k in 2..order.len() {
                let t = if k % 2 == 0 { [order[k - 2], order[k - 1], order[k]] } else { [order[k - 1], order[k - 2], order[k]] };
                tris.push(t);
            }
        } else {
            for c in order.chunks_exact(3) {
                tris.push([c[0], c[1], c[2]]);
            }
        }

        let surf_w = self.surface().w as i32;
        let surf_h = self.surface().h as i32;
        let vpt = self.viewport;
        let sc = [
            self.scissor[0].max(0),
            self.scissor[1].max(0),
            (self.scissor[0] + self.scissor[2]).min(surf_w),
            (self.scissor[1] + self.scissor[3]).min(surf_h),
        ];
        let mut screen: Vec<[SVert; 3]> = Vec::with_capacity(tris.len());
        for t in &tris {
            let poly = clip_near([&verts[t[0]], &verts[t[1]], &verts[t[2]]]);
            if poly.len() < 3 {
                continue;
            }
            let sv: Vec<SVert> = poly.iter().map(|v| project(v, vpt)).collect();
            for k in 1..sv.len() - 1 {
                let tri = [sv[0], sv[k], sv[k + 1]];
                let area = (tri[1].x - tri[0].x) * (tri[2].y - tri[0].y) - (tri[2].x - tri[0].x) * (tri[1].y - tri[0].y);
                // y points down: area > 0 is clockwise on screen
                let culled = match self.cull {
                    cmd::CULL_CW => area > 0.0,
                    cmd::CULL_CCW => area < 0.0,
                    _ => false,
                };
                if culled || area == 0.0 || !area.is_finite() {
                    continue;
                }
                screen.push(tri);
            }
        }
        let ntris = screen.len() as u64;
        self.stats.triangles += ntris;

        let texs: Vec<TexView> = self.tex.iter().map(|t| TexView::new(mem, t)).collect();
        let tex_cost: u64 = pp
            .code
            .iter()
            .filter(|i| i.op == Op::Texld)
            .map(|i| if matches!(self.tex[i.src[1].index as usize & 3].format, tex::ARGB8888 | tex::LINEAR8888) { 2 } else { 1 })
            .sum();
        let ops_per_px = (tex_cost + pp.arith_ops() as u64).max(1);
        let state = PixelState {
            prog: pp.clone(),
            pconst: self.pconst,
            blend: self.blend,
            depth_test: self.depth_test,
            depth_write: self.depth_write,
            alpha_ref: self.alpha_ref as f32 / 255.0,
            color_write: self.color_write,
            scissor: sc,
        };

        let threads = self.threads;
        let surf = match &mut self.target {
            Some((_, s)) => s,
            None => &mut self.display,
        };
        let (sw, sh) = (surf.w, surf.h);
        let (shaded, rejected) = if screen.is_empty() {
            (0, 0)
        } else if threads <= 1 || sh < 64 || screen.len() < 4 {
            raster_band(&screen, &state, &texs, &mut surf.color, &mut surf.depth, sw, 0, sh)
        } else {
            let bands = threads * 2;
            let rows = sh.div_ceil(bands);
            let screen = &screen;
            let state = &state;
            let texs = &texs;
            std::thread::scope(|scope| {
                let handles: Vec<_> = surf
                    .color
                    .chunks_mut(rows * sw)
                    .zip(surf.depth.chunks_mut(rows * sw))
                    .enumerate()
                    .map(|(b, (c, d))| {
                        scope.spawn(move || {
                            let y0 = b * rows;
                            let y1 = (y0 + rows).min(sh);
                            raster_band(screen, state, texs, c, d, sw, y0, y1)
                        })
                    })
                    .collect();
                handles.into_iter().map(|h| h.join().unwrap_or((0, 0))).fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1))
            })
        };
        drop(texs);
        self.write_back(mem);
        self.stats.pixels += shaded;
        let pcost = shaded * ops_per_px / hw::PIXEL_PIPES + rejected / (hw::PIXEL_PIPES * 4);
        vcost + ntris * 4 + pcost
    }

    /// Converts the front buffer for display.
    pub fn front_rgba(&self, out: &mut [u8]) {
        for (i, c) in self.front.iter().enumerate() {
            let o = &mut out[i * 4..i * 4 + 4];
            o[0] = (c >> 16) as u8;
            o[1] = (c >> 8) as u8;
            o[2] = *c as u8;
            o[3] = 255;
        }
    }
}

#[derive(Clone, Copy)]
struct VOut {
    pos: [f32; 4],
    /// oT0-3, oD0-1
    var: [[f32; 4]; 6],
}

#[derive(Clone, Copy)]
struct SVert {
    x: f32,
    y: f32,
    z: f32,
    inv_w: f32,
    /// varyings divided by w
    var: [[f32; 4]; 6],
}

#[inline]
fn swz(v: [f32; 4], s: &lumen::shader::Src) -> [f32; 4] {
    let mut o = [v[s.swizzle[0] as usize], v[s.swizzle[1] as usize], v[s.swizzle[2] as usize], v[s.swizzle[3] as usize]];
    if s.negate {
        for x in &mut o {
            *x = -*x;
        }
    }
    o
}

#[inline]
fn alu(op: Op, a: [f32; 4], b: [f32; 4], c: [f32; 4]) -> [f32; 4] {
    let map2 = |f: &dyn Fn(f32, f32) -> f32| [f(a[0], b[0]), f(a[1], b[1]), f(a[2], b[2]), f(a[3], b[3])];
    match op {
        Op::Mov => a,
        Op::Add => map2(&|x, y| x + y),
        Op::Sub => map2(&|x, y| x - y),
        Op::Mul => map2(&|x, y| x * y),
        Op::Mad => [a[0] * b[0] + c[0], a[1] * b[1] + c[1], a[2] * b[2] + c[2], a[3] * b[3] + c[3]],
        Op::Dp3 => [a[0] * b[0] + a[1] * b[1] + a[2] * b[2]; 4],
        Op::Dp4 => [a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3]; 4],
        Op::Rcp => [if a[0] == 0.0 { f32::MAX } else { 1.0 / a[0] }; 4],
        Op::Rsq => [if a[0] == 0.0 { f32::MAX } else { 1.0 / a[0].abs().sqrt() }; 4],
        Op::Min => map2(&|x, y| x.min(y)),
        Op::Max => map2(&|x, y| x.max(y)),
        Op::Slt => map2(&|x, y| if x < y { 1.0 } else { 0.0 }),
        Op::Sge => map2(&|x, y| if x >= y { 1.0 } else { 0.0 }),
        Op::Frc => [a[0] - a[0].floor(), a[1] - a[1].floor(), a[2] - a[2].floor(), a[3] - a[3].floor()],
        Op::Exp => [a[0].exp2(); 4],
        Op::Log => [if a[0] == 0.0 { -f32::MAX } else { a[0].abs().log2() }; 4],
        Op::Lrp => [
            a[0] * b[0] + (1.0 - a[0]) * c[0],
            a[1] * b[1] + (1.0 - a[1]) * c[1],
            a[2] * b[2] + (1.0 - a[2]) * c[2],
            a[3] * b[3] + (1.0 - a[3]) * c[3],
        ],
        Op::Cmp => [
            if a[0] >= 0.0 { b[0] } else { c[0] },
            if a[1] >= 0.0 { b[1] } else { c[1] },
            if a[2] >= 0.0 { b[2] } else { c[2] },
            if a[3] >= 0.0 { b[3] } else { c[3] },
        ],
        Op::Abs => [a[0].abs(), a[1].abs(), a[2].abs(), a[3].abs()],
        Op::Texld => a,
    }
}

#[inline]
fn write(dst: &mut [f32; 4], v: [f32; 4], mask: u8, sat: bool) {
    for k in 0..4 {
        if mask & (1 << k) != 0 {
            dst[k] = if sat { v[k].clamp(0.0, 1.0) } else { v[k] };
        }
    }
}

fn run_vertex(code: &[Instr], input: &[[f32; 4]; 8], c: &[[f32; 4]; 96]) -> VOut {
    let mut r = [[0.0f32; 4]; 12];
    let mut out = VOut { pos: [0.0, 0.0, 0.0, 1.0], var: [[0.0, 0.0, 0.0, 1.0]; 6] };
    for i in code {
        let read = |s: &lumen::shader::Src, r: &[[f32; 4]; 12]| -> [f32; 4] {
            let v = match s.file {
                File::Temp => r[s.index as usize % 12],
                File::Input => input[s.index as usize % 8],
                File::Const => c[s.index as usize % 96],
                _ => [0.0; 4],
            };
            swz(v, s)
        };
        let n = i.op.sources();
        let a = read(&i.src[0], &r);
        let b = if n > 1 { read(&i.src[1], &r) } else { [0.0; 4] };
        let cc = if n > 2 { read(&i.src[2], &r) } else { [0.0; 4] };
        let v = alu(i.op, a, b, cc);
        let dst = match i.dst_file {
            File::Temp => &mut r[i.dst_index as usize % 12],
            File::Pos => &mut out.pos,
            File::Tex => &mut out.var[i.dst_index as usize & 3],
            File::Color => &mut out.var[4 + (i.dst_index as usize & 1)],
            _ => continue,
        };
        write(dst, v, i.mask, i.saturate);
    }
    out
}

/// Clips a triangle against the near plane (z >= 0, D3D-style clip space).
fn clip_near(t: [&VOut; 3]) -> Vec<VOut> {
    let inside = |v: &VOut| v.pos[2] >= 0.0 && v.pos[3] > 1e-5;
    if t.iter().all(|v| inside(v)) {
        return vec![*t[0], *t[1], *t[2]];
    }
    let mut out = Vec::with_capacity(4);
    for k in 0..3 {
        let a = t[k];
        let b = t[(k + 1) % 3];
        let (ia, ib) = (inside(a), inside(b));
        if ia {
            out.push(*a);
        }
        if ia != ib {
            // distance to the plane z = 0 (with w > 0 nudged in)
            let da = a.pos[2].min(a.pos[3] - 1e-5);
            let db = b.pos[2].min(b.pos[3] - 1e-5);
            let f = da / (da - db);
            if f.is_finite() {
                let mut v = *a;
                for j in 0..4 {
                    v.pos[j] = a.pos[j] + (b.pos[j] - a.pos[j]) * f;
                }
                for r in 0..6 {
                    for j in 0..4 {
                        v.var[r][j] = a.var[r][j] + (b.var[r][j] - a.var[r][j]) * f;
                    }
                }
                v.pos[2] = v.pos[2].max(0.0);
                v.pos[3] = v.pos[3].max(1e-5);
                out.push(v);
            }
        }
    }
    out
}

fn project(v: &VOut, vp: [i32; 4]) -> SVert {
    let iw = 1.0 / v.pos[3];
    let mut var = v.var;
    for r in &mut var {
        for x in r.iter_mut() {
            *x *= iw;
        }
    }
    SVert {
        x: vp[0] as f32 + (v.pos[0] * iw * 0.5 + 0.5) * vp[2] as f32,
        y: vp[1] as f32 + (0.5 - v.pos[1] * iw * 0.5) * vp[3] as f32,
        z: (v.pos[2] * iw).clamp(0.0, 1.0),
        inv_w: iw,
        var,
    }
}

/// A texture as the samplers see it for one draw.
struct TexView<'a> {
    mem: &'a [u8],
    addr: usize,
    format: u32,
    lw: u32,
    lh: u32,
    w: i32,
    h: i32,
    bilinear: bool,
    clamp_u: bool,
    clamp_v: bool,
    palette: usize,
}

impl<'a> TexView<'a> {
    fn new(mem: &'a [u8], t: &TexState) -> TexView<'a> {
        TexView {
            mem,
            addr: t.addr as usize,
            format: t.format,
            lw: t.lw,
            lh: t.lh,
            w: 1 << t.lw,
            h: 1 << t.lh,
            bilinear: t.flags & cmd::TEX_BILINEAR != 0,
            clamp_u: t.flags & cmd::TEX_CLAMP_U != 0,
            clamp_v: t.flags & cmd::TEX_CLAMP_V != 0,
            palette: t.palette as usize,
        }
    }

    #[inline]
    fn byte(&self, a: usize) -> u8 {
        self.mem.get(a).copied().unwrap_or(0)
    }

    #[inline]
    fn word(&self, a: usize) -> u32 {
        match self.mem.get(a..a + 4) {
            Some(b) => u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
            None => 0,
        }
    }

    #[inline]
    fn half(&self, a: usize) -> u16 {
        match self.mem.get(a..a + 2) {
            Some(b) => u16::from_le_bytes([b[0], b[1]]),
            None => 0,
        }
    }

    /// Texel (x, y) as ARGB8888.
    #[inline]
    fn texel(&self, x: i32, y: i32) -> u32 {
        let x = if self.clamp_u { x.clamp(0, self.w - 1) } else { x & (self.w - 1) } as u32;
        let y = if self.clamp_v { y.clamp(0, self.h - 1) } else { y & (self.h - 1) } as u32;
        let i = if self.format == tex::LINEAR8888 { y * self.w as u32 + x } else { tex::texel_index(x, y, self.lw, self.lh) } as usize;
        match self.format {
            tex::ARGB8888 | tex::LINEAR8888 => self.word(self.addr + i * 4),
            tex::RGB565 => {
                let p = self.half(self.addr + i * 2) as u32;
                let r = (p >> 11) & 31;
                let g = (p >> 5) & 63;
                let b = p & 31;
                0xFF00_0000 | ((r << 3 | r >> 2) << 16) | ((g << 2 | g >> 4) << 8) | (b << 3 | b >> 2)
            }
            tex::ARGB4444 => {
                let p = self.half(self.addr + i * 2) as u32;
                let n = |s: u32| ((p >> s) & 15) * 17;
                n(12) << 24 | n(8) << 16 | n(4) << 8 | n(0)
            }
            tex::PAL8 => {
                let k = self.byte(self.addr + i) as usize;
                self.word(self.palette + k * 4)
            }
            tex::L8 => {
                let l = self.byte(self.addr + i) as u32;
                0xFF00_0000 | l << 16 | l << 8 | l
            }
            _ => 0xFFFF_00FF,
        }
    }

    fn sample(&self, u: f32, v: f32) -> [f32; 4] {
        let unpack = |c: u32| -> [f32; 4] {
            [((c >> 16) & 255) as f32 / 255.0, ((c >> 8) & 255) as f32 / 255.0, (c & 255) as f32 / 255.0, (c >> 24) as f32 / 255.0]
        };
        let fu = u * self.w as f32;
        let fv = v * self.h as f32;
        if !self.bilinear {
            return unpack(self.texel(fu.floor() as i32, fv.floor() as i32));
        }
        let (x, y) = (fu - 0.5, fv - 0.5);
        let (x0, y0) = (x.floor(), y.floor());
        let (fx, fy) = (x - x0, y - y0);
        let (x0, y0) = (x0 as i32, y0 as i32);
        let a = unpack(self.texel(x0, y0));
        let b = unpack(self.texel(x0 + 1, y0));
        let c = unpack(self.texel(x0, y0 + 1));
        let d = unpack(self.texel(x0 + 1, y0 + 1));
        let mut o = [0.0; 4];
        for k in 0..4 {
            let top = a[k] + (b[k] - a[k]) * fx;
            let bot = c[k] + (d[k] - c[k]) * fx;
            o[k] = top + (bot - top) * fy;
        }
        o
    }
}

struct PixelState {
    prog: Arc<Program>,
    pconst: [[f32; 4]; 8],
    blend: u32,
    depth_test: u32,
    depth_write: bool,
    alpha_ref: f32,
    color_write: bool,
    scissor: [i32; 4],
}

/// Runs the pixel program. `t` are texture coordinates, `v` colours.
#[inline]
fn run_pixel(st: &PixelState, texs: &[TexView], t: &[[f32; 4]; 4], v: &[[f32; 4]; 2]) -> [f32; 4] {
    let mut r = [[0.0f32; 4]; 6];
    for i in &st.prog.code {
        if i.op == Op::Texld {
            let tc = t[i.src[0].index as usize & 3];
            let s = texs[i.src[1].index as usize & 3].sample(tc[0], tc[1]);
            write(&mut r[i.dst_index as usize % 6], s, i.mask, i.saturate);
            continue;
        }
        let read = |s: &lumen::shader::Src, r: &[[f32; 4]; 6]| -> [f32; 4] {
            let x = match s.file {
                File::Temp => r[s.index as usize % 6],
                File::Input => v[s.index as usize & 1],
                File::Tex => t[s.index as usize & 3],
                File::Const => st.pconst[s.index as usize & 7],
                _ => [0.0; 4],
            };
            swz(x, s)
        };
        let n = i.op.sources();
        let a = read(&i.src[0], &r);
        let b = if n > 1 { read(&i.src[1], &r) } else { [0.0; 4] };
        let c = if n > 2 { read(&i.src[2], &r) } else { [0.0; 4] };
        let mut x = alu(i.op, a, b, c);
        for k in &mut x {
            *k = fixed12(*k);
        }
        write(&mut r[i.dst_index as usize % 6], x, i.mask, i.saturate);
    }
    r[0]
}

/// Rasterizes the triangles into rows y0..y1. `color`/`depth` hold just
/// those rows. Returns (pixels shaded, pixels rejected by depth).
#[allow(clippy::too_many_arguments)]
fn raster_band(tris: &[[SVert; 3]], st: &PixelState, texs: &[TexView], color: &mut [u32], depth: &mut [f32],
               w: usize, y0: usize, y1: usize) -> (u64, u64) {
    let mut shaded = 0u64;
    let mut rejected = 0u64;
    let sc = st.scissor;
    let by0 = (y0 as i32).max(sc[1]);
    let by1 = (y1 as i32).min(sc[3]);
    for tri in tris {
        let [a, b, c] = tri;
        let minx = a.x.min(b.x).min(c.x).floor().max(sc[0] as f32) as i32;
        let maxx = a.x.max(b.x).max(c.x).ceil().min(sc[2] as f32) as i32;
        let miny = a.y.min(b.y).min(c.y).floor().max(by0 as f32) as i32;
        let maxy = a.y.max(b.y).max(c.y).ceil().min(by1 as f32) as i32;
        if minx >= maxx || miny >= maxy {
            continue;
        }
        let area = (b.x - a.x) * (c.y - a.y) - (c.x - a.x) * (b.y - a.y);
        let inv_area = 1.0 / area;
        // edge functions, oriented so inside is positive for either winding
        let edge = |p: &SVert, q: &SVert| {
            let (ex, ey) = (q.x - p.x, q.y - p.y);
            // top-left rule bias
            let top_left = (ey < 0.0) || (ey == 0.0 && ex > 0.0);
            (p.x, p.y, ex, ey, top_left)
        };
        let es = [edge(b, c), edge(c, a), edge(a, b)];
        let sign = if area > 0.0 { 1.0 } else { -1.0 };
        let used_t = 4;
        for py in miny..maxy {
            let fy = py as f32 + 0.5;
            let row = (py as usize - y0) * w;
            for px in minx..maxx {
                let fx = px as f32 + 0.5;
                let mut wts = [0.0f32; 3];
                let mut inside = true;
                for (k, &(ox, oy, ex, ey, tl)) in es.iter().enumerate() {
                    let e = ((fx - ox) * ey - (fy - oy) * ex) * -sign;
                    let tl = if sign > 0.0 { tl } else { !tl };
                    if e < 0.0 || (e == 0.0 && !tl) {
                        inside = false;
                        break;
                    }
                    wts[k] = e;
                }
                if !inside {
                    continue;
                }
                let s = sign * inv_area;
                let (l0, l1, l2) = (wts[0] * s, wts[1] * s, wts[2] * s);
                let z = l0 * a.z + l1 * b.z + l2 * c.z;
                let idx = row + px as usize;
                let dz = depth[idx];
                let pass = match st.depth_test {
                    cmd::DEPTH_LESS => z < dz,
                    cmd::DEPTH_LEQUAL => z <= dz,
                    _ => true,
                };
                if !pass {
                    rejected += 1;
                    continue;
                }
                let iw = l0 * a.inv_w + l1 * b.inv_w + l2 * c.inv_w;
                let pw = 1.0 / iw;
                let mut t = [[0.0f32; 4]; 4];
                let mut v = [[0.0f32; 4]; 2];
                for r in 0..used_t {
                    for j in 0..4 {
                        t[r][j] = (l0 * a.var[r][j] + l1 * b.var[r][j] + l2 * c.var[r][j]) * pw;
                    }
                }
                for r in 0..2 {
                    for j in 0..4 {
                        v[r][j] = fixed12((l0 * a.var[4 + r][j] + l1 * b.var[4 + r][j] + l2 * c.var[4 + r][j]) * pw);
                    }
                }
                let out = run_pixel(st, texs, &t, &v);
                shaded += 1;
                let alpha = out[3].clamp(0.0, 1.0);
                if st.alpha_ref > 0.0 && alpha < st.alpha_ref {
                    continue;
                }
                if st.depth_write && st.depth_test != cmd::DEPTH_OFF {
                    depth[idx] = z;
                }
                if !st.color_write {
                    continue;
                }
                let src = [out[0].clamp(0.0, 1.0), out[1].clamp(0.0, 1.0), out[2].clamp(0.0, 1.0)];
                let d = color[idx];
                let dst = [((d >> 16) & 255) as f32 / 255.0, ((d >> 8) & 255) as f32 / 255.0, (d & 255) as f32 / 255.0];
                let mut o = [0.0f32; 3];
                for k in 0..3 {
                    o[k] = match st.blend {
                        cmd::BLEND_ALPHA => src[k] * alpha + dst[k] * (1.0 - alpha),
                        cmd::BLEND_ADD => (src[k] * alpha + dst[k]).min(1.0),
                        cmd::BLEND_MULTIPLY => src[k] * dst[k],
                        _ => src[k],
                    };
                }
                let a8 = if st.blend == cmd::BLEND_OPAQUE { (alpha * 255.0 + 0.5) as u32 } else { d >> 24 };
                color[idx] = a8 << 24 | ((o[0] * 255.0 + 0.5) as u32) << 16 | ((o[1] * 255.0 + 0.5) as u32) << 8 | (o[2] * 255.0 + 0.5) as u32;
            }
        }
    }
    (shaded, rejected)
}
