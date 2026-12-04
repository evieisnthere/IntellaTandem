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
    pcomp: Option<Arc<Compiled>>,
    /// Draws waiting to be rasterized (until a flush).
    jobs: Vec<Job>,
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

/// Host profiling: draw nanoseconds, draws, raster nanoseconds.
pub static PROF: [std::sync::atomic::AtomicU64; 4] = [const { std::sync::atomic::AtomicU64::new(0) }; 4];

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
            pcomp: None,
            jobs: Vec::new(),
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
        // Draws are costed by estimate as they're read and rasterized in a
        // batch, which corrects the clock; keep going if that leaves time.
        while self.get != self.put && self.clock < until && self.ring_size > 0 && guard < 1_000_000 {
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
            self.flush(mem);
        }
        self.flush(mem);
    }

    /// Executes one command; returns its cost in GPU cycles.
    fn execute(&mut self, mem: &mut [u8], op: u32, p: &[u32]) -> u64 {
        let arg = |i: usize| p.get(i).copied().unwrap_or(0);
        match op {
            cmd::NOP => 1,
            cmd::CLEAR => {
                self.flush(mem);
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
                    self.pcomp = prog.as_ref().map(|p| Arc::new(Compiled::new(p)));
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
                self.flush(mem);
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
                self.flush(mem);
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
        let _t0 = std::time::Instant::now();
        let r = self.draw_inner(mem, prim, vaddr, idx);
        PROF[0].fetch_add(_t0.elapsed().as_nanos() as u64, std::sync::atomic::Ordering::Relaxed);
        PROF[1].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        r
    }

    fn draw_inner(&mut self, mem: &mut [u8], prim: u32, vaddr: u32, idx: &[u32]) -> u64 {
        let (Some(vp), Some(pp), Some(comp)) = (self.vprog.clone(), self.pprog.clone(), self.pcomp.clone()) else {
            self.error("draw without vertex and pixel programs");
            return 4;
        };
        self.stats.draws += 1;
        // Vertex stage, with a post-transform cache.
        let lo = idx.iter().copied().min().unwrap_or(0);
        let hi = idx.iter().copied().max().unwrap_or(0);
        let mut verts: Vec<VOut> = Vec::new();
        let mut order: Vec<usize> = Vec::with_capacity(idx.len());
        if hi - lo < 1 << 16 {
            let mut cache = vec![usize::MAX; (hi - lo + 1) as usize];
            for &i in idx {
                let c = &mut cache[(i - lo) as usize];
                if *c == usize::MAX {
                    let input = self.fetch_vertex(mem, vaddr, i);
                    verts.push(run_vertex(&vp.code, &input, &self.vconst));
                    *c = verts.len() - 1;
                }
                order.push(*c);
            }
        } else {
            let mut cache: HashMap<u32, usize> = HashMap::new();
            for &i in idx {
                let slot = *cache.entry(i).or_insert_with(|| {
                    let input = self.fetch_vertex(mem, vaddr, i);
                    verts.push(run_vertex(&vp.code, &input, &self.vconst));
                    verts.len() - 1
                });
                order.push(slot);
            }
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
        let tex_cost: u64 = pp
            .code
            .iter()
            .filter(|i| i.op == Op::Texld)
            .map(|i| if matches!(self.tex[i.src[1].index as usize & 3].format, tex::ARGB8888 | tex::LINEAR8888) { 2 } else { 1 })
            .sum();
        let ops_per_px = (tex_cost + pp.arith_ops() as u64).max(1);
        let vars: Vec<usize> = (0..6).filter(|&r| comp.inputs & (1 << r) != 0).collect();
        let mut job = Job {
            st: PixelState {
                prog: comp,
                pconst: self.pconst,
                tex: self.tex,
                blend: self.blend,
                depth_test: self.depth_test,
                depth_write: self.depth_write,
                alpha_ref: self.alpha_ref as f32 / 255.0,
                color_write: self.color_write,
                scissor: sc,
            },
            tris: Vec::with_capacity(tris.len()),
            planes: Vec::new(),
            vars,
            ops_per_px,
            estimate: 0,
        };
        let mut ntris = 0u64;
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
                ntris += 1;
                job.add(&tri, area);
            }
        }
        self.stats.triangles += ntris;
        let estimate = job.estimate;
        if !job.tris.is_empty() {
            self.jobs.push(job);
        }
        vcost + ntris * 4 + estimate
    }

    /// Rasterizes the waiting draws and corrects the GPU clock from the
    /// estimate to the real cost (depth rejection is cheaper than shading).
    fn flush(&mut self, mem: &mut [u8]) {
        if self.jobs.is_empty() {
            return;
        }
        let _t1 = std::time::Instant::now();
        let jobs = std::mem::take(&mut self.jobs);
        let threads = self.threads;
        let mut counts = vec![(0u64, 0u64); jobs.len()];
        {
            let texs: Vec<[TexView; 4]> = jobs.iter().map(|j| j.st.tex.each_ref().map(|t| TexView::new(mem, t))).collect();
            let surf = match &mut self.target {
                Some((_, s)) => s,
                None => &mut self.display,
            };
            let (sw, sh) = (surf.w, surf.h);
            let work: usize = jobs.iter().map(|j| j.tris.len()).sum();
            if threads <= 1 || sh < 64 || work < 8 {
                raster_band(&jobs, &texs, &mut surf.color, &mut surf.depth, sw, 0, sh, &mut counts);
            } else {
                let rows = 16;
                let bands: Vec<std::sync::Mutex<(usize, &mut [u32], &mut [f32])>> = surf
                    .color
                    .chunks_mut(rows * sw)
                    .zip(surf.depth.chunks_mut(rows * sw))
                    .enumerate()
                    .map(|(b, (c, d))| std::sync::Mutex::new((b * rows, c, d)))
                    .collect();
                let next = std::sync::atomic::AtomicUsize::new(0);
                let (jobs, texs, bands, next) = (&jobs, &texs, &bands, &next);
                let partial: Vec<Vec<(u64, u64)>> = std::thread::scope(|scope| {
                    let hs: Vec<_> = (0..threads)
                        .map(|_| {
                            scope.spawn(move || {
                                let mut c = vec![(0u64, 0u64); jobs.len()];
                                loop {
                                    let b = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                                    let Some(band) = bands.get(b) else { break };
                                    let mut g = band.lock().unwrap();
                                    let (y0, ref mut col, ref mut dep) = *g;
                                    let y1 = (y0 + rows).min(sh);
                                    raster_band(jobs, texs, col, dep, sw, y0, y1, &mut c);
                                }
                                c
                            })
                        })
                        .collect();
                    hs.into_iter().map(|h| h.join().unwrap_or_default()).collect()
                });
                for p in partial {
                    for (k, v) in p.into_iter().enumerate() {
                        counts[k].0 += v.0;
                        counts[k].1 += v.1;
                    }
                }
            }
        }
        let mut actual = 0i64;
        let mut estimate = 0i64;
        for (j, (shaded, rejected)) in jobs.iter().zip(&counts) {
            self.stats.pixels += shaded;
            actual += (shaded * j.ops_per_px / hw::PIXEL_PIPES + rejected / (hw::PIXEL_PIPES * 4)) as i64;
            estimate += j.estimate as i64;
        }
        let delta = ((actual - estimate) * GPU_TO_CPU as i64) as f32 * self.contention;
        self.clock = (self.clock as i64 + delta as i64).max(0) as u64;
        self.write_back(mem);
        PROF[2].fetch_add(_t1.elapsed().as_nanos() as u64, std::sync::atomic::Ordering::Relaxed);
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
    /// The texture's bytes (empty if it lies outside RAM: reads give 0).
    data: &'a [u8],
    pal: &'a [u8],
    format: u32,
    m: u32,
    wide: bool,
    mask: u32,
    wm: i32,
    hm: i32,
    wf: f32,
    hf: f32,
    bilinear: bool,
    clamp_u: bool,
    clamp_v: bool,
}

/// floor() for values already clamped to a sane range.
#[inline]
fn ffloor(x: f32) -> i32 {
    // SAFETY: callers clamp x to +-2^24, well inside i32.
    let i = unsafe { x.to_int_unchecked::<i32>() };
    if (i as f32) > x { i - 1 } else { i }
}

impl<'a> TexView<'a> {
    fn new(mem: &'a [u8], t: &TexState) -> TexView<'a> {
        let (w, h) = (1usize << t.lw, 1usize << t.lh);
        let bpp = match t.format {
            tex::ARGB8888 | tex::LINEAR8888 => 4,
            tex::RGB565 | tex::ARGB4444 => 2,
            _ => 1,
        };
        let a = t.addr as usize;
        let data = mem.get(a..a + w * h * bpp).unwrap_or(&[]);
        let p = t.palette as usize;
        let pal = if t.format == tex::PAL8 { mem.get(p..p + 1024).unwrap_or(&[]) } else { &[] };
        let m = t.lw.min(t.lh);
        TexView {
            data,
            pal,
            format: t.format,
            m,
            wide: t.lw > t.lh,
            mask: (1 << m) - 1,
            wm: w as i32 - 1,
            hm: h as i32 - 1,
            wf: w as f32,
            hf: h as f32,
            bilinear: t.flags & cmd::TEX_BILINEAR != 0,
            clamp_u: t.flags & cmd::TEX_CLAMP_U != 0,
            clamp_v: t.flags & cmd::TEX_CLAMP_V != 0,
        }
    }

    #[inline]
    fn word(b: &[u8], i: usize) -> u32 {
        match b.get(i * 4..i * 4 + 4) {
            Some(b) => u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
            None => 0,
        }
    }

    /// The x part of a texel index (swizzled layouts interleave x and y).
    #[inline]
    fn ix(&self, x: i32) -> u32 {
        let x = if self.clamp_u { x.clamp(0, self.wm) } else { x & self.wm } as u32;
        if self.format == tex::LINEAR8888 {
            return x;
        }
        tex::spread(x & self.mask) | if self.wide { (x >> self.m) << (2 * self.m) } else { 0 }
    }

    #[inline]
    fn iy(&self, y: i32) -> u32 {
        let y = if self.clamp_v { y.clamp(0, self.hm) } else { y & self.hm } as u32;
        if self.format == tex::LINEAR8888 {
            return y * (self.wm as u32 + 1);
        }
        tex::spread(y & self.mask) << 1 | if self.wide { 0 } else { (y >> self.m) << (2 * self.m) }
    }

    /// Texel at a (combined) index, as ARGB8888.
    #[inline]
    fn texel(&self, i: u32) -> u32 {
        let i = i as usize;
        match self.format {
            tex::ARGB8888 | tex::LINEAR8888 => Self::word(self.data, i),
            tex::RGB565 => {
                let p = match self.data.get(i * 2..i * 2 + 2) {
                    Some(b) => u16::from_le_bytes([b[0], b[1]]) as u32,
                    None => 0,
                };
                let r = (p >> 11) & 31;
                let g = (p >> 5) & 63;
                let b = p & 31;
                0xFF00_0000 | ((r << 3 | r >> 2) << 16) | ((g << 2 | g >> 4) << 8) | (b << 3 | b >> 2)
            }
            tex::ARGB4444 => {
                let p = match self.data.get(i * 2..i * 2 + 2) {
                    Some(b) => u16::from_le_bytes([b[0], b[1]]) as u32,
                    None => 0,
                };
                let n = |s: u32| ((p >> s) & 15) * 17;
                n(12) << 24 | n(8) << 16 | n(4) << 8 | n(0)
            }
            tex::PAL8 => match self.data.get(i) {
                Some(&k) => Self::word(self.pal, k as usize),
                None => 0,
            },
            tex::L8 => {
                let l = self.data.get(i).copied().unwrap_or(0) as u32;
                0xFF00_0000 | l << 16 | l << 8 | l
            }
            _ => 0xFFFF_00FF,
        }
    }

    #[inline]
    fn sample(&self, u: f32, v: f32) -> [f32; 4] {
        const K: f32 = 1.0 / 255.0;
        let unpack = |c: u32| -> [f32; 4] {
            [((c >> 16) & 255) as f32 * K, ((c >> 8) & 255) as f32 * K, (c & 255) as f32 * K, (c >> 24) as f32 * K]
        };
        // max/min also turn NaN into a number
        let fu = (u * self.wf).max(-1.0e7).min(1.0e7);
        let fv = (v * self.hf).max(-1.0e7).min(1.0e7);
        if !self.bilinear {
            return unpack(self.texel(self.ix(ffloor(fu)) | self.iy(ffloor(fv))));
        }
        let (x, y) = (fu - 0.5, fv - 0.5);
        let (x0, y0) = (ffloor(x), ffloor(y));
        let (fx, fy) = (x - x0 as f32, y - y0 as f32);
        let (xa, xb, ya, yb) = (self.ix(x0), self.ix(x0 + 1), self.iy(y0), self.iy(y0 + 1));
        let a = unpack(self.texel(xa | ya));
        let b = unpack(self.texel(xb | ya));
        let c = unpack(self.texel(xa | yb));
        let d = unpack(self.texel(xb | yb));
        let mut o = [0.0; 4];
        for k in 0..4 {
            let top = a[k] + (b[k] - a[k]) * fx;
            let bot = c[k] + (d[k] - c[k]) * fx;
            o[k] = top + (bot - top) * fy;
        }
        o
    }
}

/// A pixel program with its operands resolved to one register file:
/// r0-5 at 0, v0-1 at 6, t0-3 at 8, c0-7 at 12.
struct Compiled {
    code: Vec<CInstr>,
    /// Which interpolated registers the program reads (bits 0-3 t0-3, 4-5 v0-1).
    inputs: u8,
}

#[derive(Clone, Copy)]
struct CSrc {
    reg: u8,
    swizzle: [u8; 4],
    negate: bool,
    plain: bool,
}

#[derive(Clone, Copy)]
struct CInstr {
    op: Op,
    n: u8,
    dst: u8,
    mask: u8,
    sat: bool,
    src: [CSrc; 3],
}

const REG_V: usize = 6;
const REG_T: usize = 8;
const REG_C: usize = 12;
const REGS: usize = 20;

impl Compiled {
    fn new(p: &Program) -> Compiled {
        let mut inputs = 0u8;
        let code = p
            .code
            .iter()
            .map(|i| {
                let n = i.op.sources();
                let mut src = [CSrc { reg: 0, swizzle: [0, 1, 2, 3], negate: false, plain: true }; 3];
                for (k, s) in i.src.iter().enumerate().take(n) {
                    let reg = match s.file {
                        File::Temp => s.index as usize % 6,
                        File::Input => {
                            inputs |= 16 << (s.index & 1);
                            REG_V + (s.index as usize & 1)
                        }
                        File::Tex => {
                            inputs |= 1 << (s.index & 3);
                            REG_T + (s.index as usize & 3)
                        }
                        File::Const => REG_C + (s.index as usize & 7),
                        // samplers: the index is all texld needs
                        _ => s.index as usize & 3,
                    };
                    src[k] = CSrc { reg: reg as u8, swizzle: s.swizzle, negate: s.negate, plain: s.swizzle == [0, 1, 2, 3] && !s.negate };
                }
                if i.op == Op::Texld {
                    // texld always reads its coordinates from t[n]
                    inputs |= 1 << (i.src[0].index & 3);
                    src[0].reg = (REG_T + (i.src[0].index as usize & 3)) as u8;
                    src[1].reg = i.src[1].index & 3;
                }
                CInstr { op: i.op, n: n as u8, dst: (i.dst_index % 6), mask: i.mask, sat: i.saturate, src }
            })
            .collect();
        Compiled { code, inputs }
    }
}

/// Everything the rasterizer needs for one draw's pixels.
struct PixelState {
    prog: Arc<Compiled>,
    pconst: [[f32; 4]; 8],
    tex: [TexState; 4],
    blend: u32,
    depth_test: u32,
    depth_write: bool,
    alpha_ref: f32,
    color_write: bool,
    scissor: [i32; 4],
}

/// A set-up triangle: bounds, edge equations and attribute planes.
struct Tri {
    bounds: [i32; 4],
    /// Edge functions A*x + B*y + C, positive inside.
    edges: [[f32; 3]; 3],
    /// Whether a pixel exactly on the edge is inside (top-left rule).
    tl: [bool; 3],
    /// Index of this triangle's first plane in `Job::planes`.
    plane: usize,
}

/// A draw waiting for the rasterizer.
struct Job {
    st: PixelState,
    tris: Vec<Tri>,
    /// Per triangle: z, 1/w, then 4 per interpolated register, each as
    /// (value at 0,0, d/dx, d/dy).
    planes: Vec<[f32; 3]>,
    /// The interpolated registers, as indices into SVert::var.
    vars: Vec<usize>,
    ops_per_px: u64,
    estimate: u64,
}

fn plane(a: &SVert, b: &SVert, c: &SVert, fa: f32, fb: f32, fc: f32, inv_area: f32) -> [f32; 3] {
    let dx = ((fb - fa) * (c.y - a.y) - (fc - fa) * (b.y - a.y)) * inv_area;
    let dy = ((fc - fa) * (b.x - a.x) - (fb - fa) * (c.x - a.x)) * inv_area;
    [fa - dx * a.x - dy * a.y, dx, dy]
}

impl Job {
    fn add(&mut self, tri: &[SVert; 3], area: f32) {
        let [a, b, c] = tri;
        let sc = self.st.scissor;
        let minx = a.x.min(b.x).min(c.x).floor().max(sc[0] as f32) as i32;
        let maxx = a.x.max(b.x).max(c.x).ceil().min(sc[2] as f32) as i32;
        let miny = a.y.min(b.y).min(c.y).floor().max(sc[1] as f32) as i32;
        let maxy = a.y.max(b.y).max(c.y).ceil().min(sc[3] as f32) as i32;
        if minx >= maxx || miny >= maxy {
            return;
        }
        let sign = if area > 0.0 { 1.0 } else { -1.0 };
        let mut edges = [[0.0; 3]; 3];
        let mut tl = [false; 3];
        for (k, (p, q)) in [(b, c), (c, a), (a, b)].into_iter().enumerate() {
            let (ex, ey) = (q.x - p.x, q.y - p.y);
            // e = ((x - px) * ey - (y - py) * ex) * -sign
            edges[k] = [-sign * ey, sign * ex, -sign * (ex * p.y - ey * p.x)];
            let top_left = (ey < 0.0) || (ey == 0.0 && ex > 0.0);
            tl[k] = if sign > 0.0 { top_left } else { !top_left };
        }
        let inv = 1.0 / area;
        let at = self.planes.len();
        self.planes.push(plane(a, b, c, a.z, b.z, c.z, inv));
        self.planes.push(plane(a, b, c, a.inv_w, b.inv_w, c.inv_w, inv));
        for &r in &self.vars {
            for j in 0..4 {
                self.planes.push(plane(a, b, c, a.var[r][j], b.var[r][j], c.var[r][j], inv));
            }
        }
        let on_screen = ((maxx - minx) * (maxy - miny)) as f32;
        self.estimate += (area.abs() * 0.5).min(on_screen) as u64 * self.ops_per_px / hw::PIXEL_PIPES;
        self.tris.push(Tri { bounds: [minx, maxx, miny, maxy], edges, tl, plane: at });
    }
}

#[inline]
fn alu(op: Op, a: [f32; 4], b: [f32; 4], c: [f32; 4]) -> [f32; 4] {
    match op {
        Op::Mov | Op::Texld => a,
        Op::Add => [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]],
        Op::Sub => [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]],
        Op::Mul => [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]],
        Op::Mad => [a[0] * b[0] + c[0], a[1] * b[1] + c[1], a[2] * b[2] + c[2], a[3] * b[3] + c[3]],
        Op::Dp3 => [a[0] * b[0] + a[1] * b[1] + a[2] * b[2]; 4],
        Op::Dp4 => [a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3]; 4],
        Op::Rcp => [if a[0] == 0.0 { f32::MAX } else { 1.0 / a[0] }; 4],
        Op::Rsq => [if a[0] == 0.0 { f32::MAX } else { 1.0 / a[0].abs().sqrt() }; 4],
        Op::Min => [a[0].min(b[0]), a[1].min(b[1]), a[2].min(b[2]), a[3].min(b[3])],
        Op::Max => [a[0].max(b[0]), a[1].max(b[1]), a[2].max(b[2]), a[3].max(b[3])],
        Op::Slt => [(a[0] < b[0]) as u8 as f32, (a[1] < b[1]) as u8 as f32, (a[2] < b[2]) as u8 as f32, (a[3] < b[3]) as u8 as f32],
        Op::Sge => [(a[0] >= b[0]) as u8 as f32, (a[1] >= b[1]) as u8 as f32, (a[2] >= b[2]) as u8 as f32, (a[3] >= b[3]) as u8 as f32],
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
    }
}

#[inline]
fn write(dst: &mut [f32; 4], v: [f32; 4], mask: u8, sat: bool) {
    if mask == 15 && !sat {
        *dst = v;
        return;
    }
    for k in 0..4 {
        if mask & (1 << k) != 0 {
            dst[k] = if sat { v[k].clamp(0.0, 1.0) } else { v[k] };
        }
    }
}

#[inline]
fn fetch(r: &[[f32; 4]; REGS], s: &CSrc) -> [f32; 4] {
    let v = r[s.reg as usize];
    if s.plain {
        return v;
    }
    let mut o = [v[s.swizzle[0] as usize & 3], v[s.swizzle[1] as usize & 3], v[s.swizzle[2] as usize & 3], v[s.swizzle[3] as usize & 3]];
    if s.negate {
        for x in &mut o {
            *x = -*x;
        }
    }
    o
}

/// Runs the pixel program over the register file (inputs already loaded).
#[inline]
fn run_pixel(prog: &Compiled, texs: &[TexView; 4], r: &mut [[f32; 4]; REGS]) -> [f32; 4] {
    for i in &prog.code {
        if i.op == Op::Texld {
            let tc = r[i.src[0].reg as usize];
            let s = texs[i.src[1].reg as usize & 3].sample(tc[0], tc[1]);
            write(&mut r[i.dst as usize], s, i.mask, i.sat);
            continue;
        }
        let a = fetch(r, &i.src[0]);
        let b = if i.n > 1 { fetch(r, &i.src[1]) } else { [0.0; 4] };
        let c = if i.n > 2 { fetch(r, &i.src[2]) } else { [0.0; 4] };
        let mut x = alu(i.op, a, b, c);
        for k in &mut x {
            *k = fixed12(*k);
        }
        write(&mut r[i.dst as usize], x, i.mask, i.sat);
    }
    r[0]
}

/// Rasterizes every job into rows y0..y1. `color`/`depth` hold just those
/// rows. Returns (pixels shaded, pixels rejected by depth) per job.
fn raster_band(jobs: &[Job], texs: &[[TexView; 4]], color: &mut [u32], depth: &mut [f32], w: usize, y0: usize, y1: usize,
               counts: &mut [(u64, u64)]) {
    let mut r = [[0.0f32; 4]; REGS];
    for (ji, job) in jobs.iter().enumerate() {
        let st = &job.st;
        let prog = &*st.prog;
        let tv = &texs[ji];
        r[REG_C..REG_C + 8].copy_from_slice(&st.pconst);
        let (mut shaded, mut rejected) = (0u64, 0u64);
        let nv = job.vars.len();
        for tri in &job.tris {
            let [minx, maxx, miny, maxy] = tri.bounds;
            let miny = miny.max(y0 as i32);
            let maxy = maxy.min(y1 as i32);
            if miny >= maxy {
                continue;
            }
            let pl = &job.planes[tri.plane..tri.plane + 2 + nv * 4];
            let e = &tri.edges;
            for py in miny..maxy {
                let fy = py as f32 + 0.5;
                let row = (py as usize - y0) * w;
                let fx0 = minx as f32 + 0.5;
                let mut ev = [
                    e[0][0] * fx0 + e[0][1] * fy + e[0][2],
                    e[1][0] * fx0 + e[1][1] * fy + e[1][2],
                    e[2][0] * fx0 + e[2][1] * fy + e[2][2],
                ];
                let mut entered = false;
                for px in minx..maxx {
                    let inside = (0..3).all(|k| ev[k] > 0.0 || (ev[k] == 0.0 && tri.tl[k]));
                    ev[0] += e[0][0];
                    ev[1] += e[1][0];
                    ev[2] += e[2][0];
                    if !inside {
                        if entered {
                            break;
                        }
                        continue;
                    }
                    entered = true;
                    let fx = px as f32 + 0.5;
                    let z = (pl[0][0] + pl[0][1] * fx + pl[0][2] * fy).clamp(0.0, 1.0);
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
                    let pw = 1.0 / (pl[1][0] + pl[1][1] * fx + pl[1][2] * fy);
                    for (k, &v) in job.vars.iter().enumerate() {
                        let reg = if v < 4 { REG_T + v } else { REG_V + v - 4 };
                        let p = &pl[2 + k * 4..6 + k * 4];
                        let mut o = [0.0; 4];
                        for j in 0..4 {
                            o[j] = (p[j][0] + p[j][1] * fx + p[j][2] * fy) * pw;
                        }
                        if v >= 4 {
                            for x in &mut o {
                                *x = fixed12(*x);
                            }
                        }
                        r[reg] = o;
                    }
                    for t in &mut r[..6] {
                        *t = [0.0; 4];
                    }
                    let out = run_pixel(prog, tv, &mut r);
                    shaded += 1;
                    let alpha = out[3].max(0.0).min(1.0);
                    if st.alpha_ref > 0.0 && alpha < st.alpha_ref {
                        continue;
                    }
                    if st.depth_write && st.depth_test != cmd::DEPTH_OFF {
                        depth[idx] = z;
                    }
                    if !st.color_write {
                        continue;
                    }
                    // max/min (not clamp) so NaN becomes 0
                    let src = [out[0].max(0.0).min(1.0), out[1].max(0.0).min(1.0), out[2].max(0.0).min(1.0)];
                    let d = color[idx];
                    const K: f32 = 1.0 / 255.0;
                    let dst = [((d >> 16) & 255) as f32 * K, ((d >> 8) & 255) as f32 * K, (d & 255) as f32 * K];
                    let o = match st.blend {
                        cmd::BLEND_ALPHA => [0, 1, 2].map(|k| src[k] * alpha + dst[k] * (1.0 - alpha)),
                        cmd::BLEND_ADD => [0, 1, 2].map(|k| (src[k] * alpha + dst[k]).min(1.0)),
                        cmd::BLEND_MULTIPLY => [0, 1, 2].map(|k| src[k] * dst[k]),
                        _ => src,
                    };
                    let a8 = if st.blend == cmd::BLEND_OPAQUE { (alpha * 255.0 + 0.5) as u32 } else { d >> 24 };
                    // SAFETY: o is in 0..=1 (clamped sources and blends)
                    let q = |x: f32| unsafe { (x * 255.0 + 0.5).to_int_unchecked::<u32>() } & 255;
                    color[idx] = (a8 & 255) << 24 | q(o[0]) << 16 | q(o[1]) << 8 | q(o[2]);
                }
            }
        }
        counts[ji].0 += shaded;
        counts[ji].1 += rejected;
    }
}
