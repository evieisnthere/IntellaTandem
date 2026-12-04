//! Lumen Prix data shared by the game and the asset builder: the Harbour
//! Loop's layout and the disc file formats.

/// Distance between path samples, in metres.
pub const STEP: f32 = 4.0;
/// Path samples per streamed track section.
pub const SECTION_SAMPLES: usize = 24;

/// Sample flags.
pub const F_BOOST: u32 = 1;
pub const F_TUNNEL: u32 = 2;
pub const F_START: u32 = 4;
pub const F_BRIDGE: u32 = 8;

/// A control point of the circuit: position, track width and banking.
#[derive(Clone, Copy, Debug)]
pub struct Ctrl {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub width: f32,
    /// degrees, positive leans the track into a right-hand turn
    pub bank: f32,
    pub flags: u32,
}

const fn c(x: f32, z: f32, y: f32, width: f32, bank: f32, flags: u32) -> Ctrl {
    Ctrl { x, y, z, width, bank, flags }
}

/// The Harbour Loop, driven in this order. Units are metres; y is up.
pub const HARBOUR_LOOP: &[Ctrl] = &[
    c(0.0, 0.0, 8.0, 30.0, 0.0, F_START),
    c(260.0, 0.0, 8.0, 30.0, 0.0, 0),
    c(520.0, -10.0, 8.0, 30.0, 0.0, F_BOOST),
    c(780.0, 30.0, 10.0, 28.0, 8.0, 0),
    c(960.0, 200.0, 16.0, 28.0, 14.0, 0),
    c(990.0, 430.0, 26.0, 26.0, 10.0, 0),
    c(860.0, 610.0, 34.0, 26.0, 6.0, F_BRIDGE),
    c(660.0, 650.0, 36.0, 24.0, -4.0, F_BRIDGE),
    c(520.0, 560.0, 34.0, 24.0, 10.0, 0),
    c(380.0, 620.0, 30.0, 24.0, -10.0, F_BOOST),
    c(220.0, 760.0, 24.0, 26.0, -6.0, 0),
    c(40.0, 810.0, 16.0, 28.0, -12.0, 0),
    c(-130.0, 730.0, 12.0, 30.0, -22.0, 0),
    c(-170.0, 570.0, 12.0, 30.0, -22.0, 0),
    c(-60.0, 470.0, 10.0, 28.0, -6.0, 0),
    c(120.0, 430.0, 6.0, 24.0, 6.0, F_TUNNEL),
    c(250.0, 320.0, 4.0, 24.0, 10.0, F_TUNNEL),
    c(80.0, 240.0, 6.0, 26.0, 0.0, F_BOOST),
    c(-150.0, 200.0, 8.0, 28.0, -10.0, 0),
    c(-260.0, 90.0, 8.0, 30.0, -16.0, 0),
    c(-170.0, 0.0, 8.0, 30.0, -6.0, 0),
];

pub type V3 = [f32; 3];

pub fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
pub fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
pub fn mul(a: V3, s: f32) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}
pub fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
pub fn len(a: V3) -> f32 {
    dot(a, a).sqrt()
}
pub fn norm(a: V3) -> V3 {
    let l = len(a);
    if l > 0.0 {
        mul(a, 1.0 / l)
    } else {
        a
    }
}
pub fn lerp(a: V3, b: V3, t: f32) -> V3 {
    add(a, mul(sub(b, a), t))
}

/// One sample of the track's centre line.
#[derive(Clone, Copy, Debug, Default)]
pub struct Sample {
    pub pos: V3,
    pub fwd: V3,
    /// Across the track, to the driver's right (banked).
    pub right: V3,
    /// Track surface normal (banked).
    pub up: V3,
    pub width: f32,
    pub flags: u32,
}

/// The racing line data: samples every `STEP` metres around the loop.
#[derive(Clone, Debug, Default)]
pub struct Path {
    pub samples: Vec<Sample>,
}

impl Path {
    pub fn length(&self) -> f32 {
        self.samples.len() as f32 * STEP
    }

    pub fn sections(&self) -> usize {
        self.samples.len().div_ceil(SECTION_SAMPLES)
    }

    pub fn at(&self, i: isize) -> &Sample {
        let n = self.samples.len() as isize;
        &self.samples[i.rem_euclid(n) as usize]
    }

    /// Interpolated sample at distance `d` along the loop.
    pub fn eval(&self, d: f32) -> Sample {
        let n = self.samples.len();
        let f = (d / STEP).rem_euclid(n as f32);
        let i = f as usize % n;
        let t = f - i as f32;
        let a = &self.samples[i];
        let b = &self.samples[(i + 1) % n];
        Sample {
            pos: lerp(a.pos, b.pos, t),
            fwd: norm(lerp(a.fwd, b.fwd, t)),
            right: norm(lerp(a.right, b.right, t)),
            up: norm(lerp(a.up, b.up, t)),
            width: a.width + (b.width - a.width) * t,
            flags: if t < 0.5 { a.flags } else { b.flags },
        }
    }

    /// Projects a point onto the track near sample `hint`: returns (distance
    /// along the loop, signed lateral offset, height above the surface).
    pub fn locate(&self, p: V3, hint: f32) -> (f32, f32, f32) {
        let n = self.samples.len() as isize;
        let h = (hint / STEP) as isize;
        let mut best = (f32::MAX, 0isize);
        for k in -12..=12 {
            let s = self.at(h + k);
            let d = len(sub(p, s.pos));
            if d < best.0 {
                best = (d, h + k);
            }
        }
        let i = best.1.rem_euclid(n);
        let s = self.at(i);
        let rel = sub(p, s.pos);
        let along = dot(rel, s.fwd).clamp(-STEP * 1.5, STEP * 1.5);
        let d = (i as f32 * STEP + along).rem_euclid(self.length());
        let e = self.eval(d);
        let rel = sub(p, e.pos);
        (d, dot(rel, e.right), dot(rel, e.up))
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"LPP1");
        out.extend_from_slice(&(self.samples.len() as u32).to_le_bytes());
        for s in &self.samples {
            for v in [s.pos, s.fwd, s.right, s.up] {
                for x in v {
                    out.extend_from_slice(&x.to_le_bytes());
                }
            }
            out.extend_from_slice(&s.width.to_le_bytes());
            out.extend_from_slice(&s.flags.to_le_bytes());
        }
        out
    }

    pub fn decode(b: &[u8]) -> Option<Path> {
        if b.get(..4)? != b"LPP1" {
            return None;
        }
        let n = u32::from_le_bytes(b[4..8].try_into().ok()?) as usize;
        let mut r = Reader { b, i: 8 };
        let mut samples = Vec::with_capacity(n);
        for _ in 0..n {
            let v = |r: &mut Reader| -> Option<V3> { Some([r.f32()?, r.f32()?, r.f32()?]) };
            samples.push(Sample { pos: v(&mut r)?, fwd: v(&mut r)?, right: v(&mut r)?, up: v(&mut r)?, width: r.f32()?, flags: r.u32()? });
        }
        Some(Path { samples })
    }
}

pub struct Reader<'a> {
    pub b: &'a [u8],
    pub i: usize,
}

impl Reader<'_> {
    pub fn u32(&mut self) -> Option<u32> {
        let v = u32::from_le_bytes(self.b.get(self.i..self.i + 4)?.try_into().ok()?);
        self.i += 4;
        Some(v)
    }
    pub fn f32(&mut self) -> Option<f32> {
        self.u32().map(f32::from_bits)
    }
}

/// Builds the path from control points: a closed centripetal Catmull-Rom
/// spline, resampled every `STEP` metres.
pub fn build_path(ctrl: &[Ctrl]) -> Path {
    let n = ctrl.len();
    let p = |i: isize| -> [f32; 5] {
        let c = &ctrl[i.rem_euclid(n as isize) as usize];
        [c.x, c.y, c.z, c.width, c.bank]
    };
    let cr = |a: [f32; 5], b: [f32; 5], cc: [f32; 5], d: [f32; 5], t: f32| -> [f32; 5] {
        let mut o = [0.0; 5];
        for k in 0..5 {
            let (p0, p1, p2, p3) = (a[k], b[k], cc[k], d[k]);
            o[k] = 0.5 * (2.0 * p1 + (-p0 + p2) * t + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t * t + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * t * t * t);
        }
        o
    };
    // dense polyline
    let mut dense: Vec<([f32; 5], u32)> = Vec::new();
    for i in 0..n as isize {
        for s in 0..200 {
            let t = s as f32 / 200.0;
            let v = cr(p(i - 1), p(i), p(i + 1), p(i + 2), t);
            let flags = ctrl[i as usize].flags;
            dense.push((v, flags));
        }
    }
    // resample by arc length
    let mut out = Vec::new();
    let mut acc = 0.0;
    let mut next = 0.0;
    for k in 0..dense.len() {
        let a = dense[k].0;
        let b = dense[(k + 1) % dense.len()].0;
        let seg = len(sub([b[0], b[1], b[2]], [a[0], a[1], a[2]]));
        while next <= acc + seg && seg > 0.0 {
            let t = (next - acc) / seg;
            let mut v = [0.0; 5];
            for j in 0..5 {
                v[j] = a[j] + (b[j] - a[j]) * t;
            }
            out.push((v, dense[k].1));
            next += STEP;
        }
        acc += seg;
    }
    let m = out.len();
    let mut samples = Vec::with_capacity(m);
    for i in 0..m {
        let (v, flags) = out[i];
        let pos = [v[0], v[1], v[2]];
        let a = out[(i + m - 1) % m].0;
        let b = out[(i + 1) % m].0;
        let fwd = norm(sub([b[0], b[1], b[2]], [a[0], a[1], a[2]]));
        let flat_right = norm(cross(fwd, [0.0, 1.0, 0.0]));
        let up0 = norm(cross(flat_right, fwd));
        let bank = v[4].to_radians();
        let (s, c) = bank.sin_cos();
        // positive bank tilts the right edge down (leans into right turns)
        let right = norm(add(mul(flat_right, c), mul(up0, -s)));
        let up = norm(cross(right, fwd));
        samples.push(Sample { pos, fwd, right, up, width: v[3], flags });
    }
    // the start line flag only on the very first samples
    for (i, s) in samples.iter_mut().enumerate() {
        if s.flags & F_START != 0 && i > 2 {
            s.flags &= !F_START;
        }
    }
    Path { samples }
}

/// A streamed track section: vertices (pos f32x3, uv f32x2, colour u8x4),
/// u16 indices and one batch per material.
#[derive(Clone, Debug, Default)]
pub struct Section {
    pub center: V3,
    pub radius: f32,
    pub verts: Vec<u8>,
    pub indices: Vec<u16>,
    /// (material, first index, index count)
    pub batches: Vec<(u32, u32, u32)>,
}

pub const VERTEX_BYTES: usize = 24;

impl Section {
    pub fn vertex_count(&self) -> usize {
        self.verts.len() / VERTEX_BYTES
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut o = Vec::new();
        o.extend_from_slice(b"LPS1");
        for x in self.center {
            o.extend_from_slice(&x.to_le_bytes());
        }
        o.extend_from_slice(&self.radius.to_le_bytes());
        o.extend_from_slice(&(self.vertex_count() as u32).to_le_bytes());
        o.extend_from_slice(&(self.indices.len() as u32).to_le_bytes());
        o.extend_from_slice(&(self.batches.len() as u32).to_le_bytes());
        for b in &self.batches {
            o.extend_from_slice(&b.0.to_le_bytes());
            o.extend_from_slice(&b.1.to_le_bytes());
            o.extend_from_slice(&b.2.to_le_bytes());
        }
        // pad to 4 so the vertex data stays aligned
        o.extend_from_slice(&self.verts);
        for i in &self.indices {
            o.extend_from_slice(&i.to_le_bytes());
        }
        o
    }
}

/// Where the parts of a decoded section sit in its buffer.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SectionView {
    pub center: V3,
    pub radius: f32,
    pub verts: usize,
    pub vert_off: usize,
    pub idx_off: usize,
    pub indices: usize,
    pub batch_off: usize,
    pub batches: usize,
}

impl SectionView {
    pub fn parse(b: &[u8]) -> Option<SectionView> {
        if b.get(..4)? != b"LPS1" {
            return None;
        }
        let mut r = Reader { b, i: 4 };
        let center = [r.f32()?, r.f32()?, r.f32()?];
        let radius = r.f32()?;
        let verts = r.u32()? as usize;
        let indices = r.u32()? as usize;
        let batches = r.u32()? as usize;
        let batch_off = r.i;
        let vert_off = batch_off + batches * 12;
        let idx_off = vert_off + verts * VERTEX_BYTES;
        if idx_off + indices * 2 > b.len() {
            return None;
        }
        Some(SectionView { center, radius, verts, vert_off, idx_off, indices, batch_off, batches })
    }

    pub fn batch(&self, b: &[u8], k: usize) -> (u32, u32, u32) {
        let mut r = Reader { b, i: self.batch_off + k * 12 };
        (r.u32().unwrap_or(0), r.u32().unwrap_or(0), r.u32().unwrap_or(0))
    }
}

/// Texture file: "LPT1", format, log2 w, log2 h, palette entries, then the
/// palette (ARGB) and swizzled texels.
pub fn texture_header(format: u32, lw: u32, lh: u32, pal: u32) -> Vec<u8> {
    let mut o = Vec::new();
    o.extend_from_slice(b"LPT1");
    for v in [format, lw, lh, pal] {
        o.extend_from_slice(&v.to_le_bytes());
    }
    o
}

/// Materials, as used in section batches and texture file names.
pub mod mat {
    pub const ROAD: u32 = 0;
    pub const WALL: u32 = 1;
    pub const FACADE: u32 = 2;
    pub const CONCRETE: u32 = 3;
    pub const BOOST: u32 = 4;
    pub const NEON: u32 = 5;
    pub const GANTRY: u32 = 6;
    pub const COUNT: u32 = 7;
    pub const NAMES: [&str; 7] = ["road", "wall", "facade", "concrete", "boost", "neon", "gantry"];
}

/// Boost pads: in boost zones, a 12 m pad every 64 m, in the middle lane.
pub fn boost_pad(i: usize, flags: u32) -> bool {
    flags & F_BOOST != 0 && i % 16 < 3
}
pub const PAD_HALF_WIDTH: f32 = 5.0;
/// Barrier height.
pub const WALL_HEIGHT: f32 = 1.4;
