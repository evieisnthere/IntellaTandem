//! Track section geometry: the road deck, barriers with neon strips, boost
//! pads, tunnels, gantries, support pillars and the city's buildings.
//! Lighting is baked into vertex colours (an evening sun from the west).

use common::*;

pub struct Mesh {
    verts: Vec<u8>,
    count: usize,
    lists: Vec<Vec<u16>>,
    min: V3,
    max: V3,
}

pub fn rgba(r: f32, g: f32, b: f32, a: f32) -> u32 {
    let c = |x: f32| (x.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
    c(r) | c(g) << 8 | c(b) << 16 | c(a) << 24
}

/// Evening sun, low in the west.
const SUN: V3 = [-0.62, 0.45, 0.22];

pub fn shade(base: V3, n: V3, ambient: f32) -> u32 {
    let d = dot(norm(n), norm(SUN)).max(0.0);
    let warm = [1.0, 0.78, 0.6];
    let sky = [0.45, 0.5, 0.75];
    let mut o = [0.0; 3];
    for k in 0..3 {
        o[k] = base[k] * (sky[k] * ambient + warm[k] * d * 0.9);
    }
    rgba(o[0], o[1], o[2], 1.0)
}

impl Mesh {
    pub fn new() -> Mesh {
        Mesh { verts: Vec::new(), count: 0, lists: vec![Vec::new(); mat::COUNT as usize], min: [f32::MAX; 3], max: [f32::MIN; 3] }
    }

    pub fn v(&mut self, p: V3, uv: [f32; 2], col: u32) -> u16 {
        for k in 0..3 {
            self.min[k] = self.min[k].min(p[k]);
            self.max[k] = self.max[k].max(p[k]);
        }
        for x in p {
            self.verts.extend_from_slice(&x.to_le_bytes());
        }
        for x in uv {
            self.verts.extend_from_slice(&x.to_le_bytes());
        }
        self.verts.extend_from_slice(&col.to_le_bytes());
        self.count += 1;
        assert!(self.count < 65536, "section too big");
        (self.count - 1) as u16
    }

    pub fn tri(&mut self, m: u32, a: u16, b: u16, c: u16) {
        self.lists[m as usize].extend_from_slice(&[a, b, c]);
    }

    pub fn quad(&mut self, m: u32, a: u16, b: u16, c: u16, d: u16) {
        self.tri(m, a, b, c);
        self.tri(m, a, c, d);
    }

    /// A flat quad from four corners with uv rectangle and one colour each.
    #[allow(clippy::too_many_arguments)]
    pub fn face(&mut self, m: u32, p: [V3; 4], uv: [[f32; 2]; 4], col: u32) {
        let i: Vec<u16> = (0..4).map(|k| self.v(p[k], uv[k], col)).collect();
        self.quad(m, i[0], i[1], i[2], i[3]);
    }

    /// An upright box: footprint corners (y ignored), from y0 to y1.
    pub fn block(&mut self, m: u32, corners: [V3; 4], y0: f32, y1: f32, base: V3, tex_scale: f32, roof: Option<u32>) {
        for k in 0..4 {
            let a = corners[k];
            let b = corners[(k + 1) % 4];
            let w = len(sub(b, a));
            let n = cross(sub(b, a), [0.0, 1.0, 0.0]);
            let col = shade(base, n, 0.55);
            let (u1, v1) = (w / tex_scale, (y1 - y0) / tex_scale);
            self.face(m, [[a[0], y0, a[2]], [b[0], y0, b[2]], [b[0], y1, b[2]], [a[0], y1, a[2]]],
                      [[0.0, v1], [u1, v1], [u1, 0.0], [0.0, 0.0]], col);
        }
        if let Some(rm) = roof {
            let col = shade(mul(base, 0.5), [0.0, 1.0, 0.0], 0.5);
            let c: Vec<V3> = corners.iter().map(|c| [c[0], y1, c[2]]).collect();
            self.face(rm, [c[0], c[1], c[2], c[3]], [[0.0, 0.0], [0.2, 0.0], [0.2, 0.2], [0.0, 0.2]], col);
        }
    }

    pub fn finish(self) -> Section {
        let mut indices = Vec::new();
        let mut batches = Vec::new();
        for (m, l) in self.lists.iter().enumerate() {
            if !l.is_empty() {
                batches.push((m as u32, indices.len() as u32, l.len() as u32));
                indices.extend_from_slice(l);
            }
        }
        let center = mul(add(self.min, self.max), 0.5);
        let radius = len(sub(self.max, self.min)) * 0.5;
        Section { center, radius, verts: self.verts, indices, batches }
    }
}

struct Rng(u32);

impl Rng {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(1664525).wrapping_add(1013904223);
        (self.0 >> 8) as f32 / (1u32 << 24) as f32
    }
}

const DECK: f32 = 1.6;

fn road(m: &mut Mesh, path: &Path, i0: usize) {
    let n = path.samples.len();
    for k in 0..SECTION_SAMPLES {
        if i0 + k >= n {
            break;
        }
        let i = i0 + k;
        let (a, b) = (path.at(i as isize), path.at(i as isize + 1));
        let tunnel = a.flags & F_TUNNEL != 0;
        let v0 = (i0 + k) as f32 * STEP / 16.0;
        let v1 = v0 + STEP / 16.0;
        let edge = |s: &Sample, side: f32, extra: f32| add(s.pos, mul(s.right, side * (s.width * 0.5 + extra)));
        let light = if tunnel { 0.5 } else { 1.0 };

        // road surface: three columns so the middle can be lit differently
        let surf = |s: &Sample, t: f32| add(s.pos, mul(s.right, (t - 0.5) * s.width));
        let cols = [0.0, 0.5, 1.0];
        let mut ids = Vec::new();
        for (row, s) in [(v0, a), (v1, b)] {
            for &t in &cols {
                let mid = 1.0 - (t - 0.5f32).abs() * 0.5;
                let c = shade(mul([0.78, 0.8, 0.9], light * mid), s.up, 0.9);
                ids.push(m.v(surf(s, t), [t, row], c));
            }
        }
        m.quad(mat::ROAD, ids[0], ids[1], ids[4], ids[3]);
        m.quad(mat::ROAD, ids[1], ids[2], ids[5], ids[4]);

        // boost pads
        if boost_pad(i, a.flags) {
            let lift = |s: &Sample, x: f32| add(add(s.pos, mul(s.right, x)), mul(s.up, 0.06));
            let pv = (i % 16) as f32;
            let c = rgba(1.0, 1.0, 1.0, 1.0);
            m.face(mat::BOOST, [lift(a, -PAD_HALF_WIDTH), lift(a, PAD_HALF_WIDTH), lift(b, PAD_HALF_WIDTH), lift(b, -PAD_HALF_WIDTH)],
                   [[0.0, pv], [1.0, pv], [1.0, pv + 1.0], [0.0, pv + 1.0]], c);
        }

        // start line
        if a.flags & F_START != 0 && k < 1 {
            let lift = |s: &Sample, x: f32, f: f32| add(add(add(s.pos, mul(s.right, x)), mul(s.up, 0.05)), mul(s.fwd, f));
            let c = rgba(1.0, 1.0, 1.0, 1.0);
            let w = a.width * 0.5;
            m.face(mat::GANTRY, [lift(a, -w, 0.0), lift(a, w, 0.0), lift(a, w, 2.0), lift(a, -w, 2.0)],
                   [[0.0, 0.5], [8.0, 0.5], [8.0, 1.0], [0.0, 1.0]], c);
        }

        // barriers on both sides
        let wall_h = if tunnel { 7.5 } else { WALL_HEIGHT };
        for side in [-1.0f32, 1.0] {
            let (pa, pb) = (edge(a, side, 0.0), edge(b, side, 0.0));
            let up_a = mul(a.up, wall_h);
            let up_b = mul(b.up, wall_h);
            let n_in = mul(a.right, -side);
            let wc = shade(mul([0.85, 0.88, 0.95], light), n_in, 0.8);
            let u0 = (i0 + k) as f32 * STEP / 24.0;
            let u1 = u0 + STEP / 24.0;
            let vt = if tunnel { 4.0 } else { 1.0 };
            let (q0, q1, q2, q3) = if side < 0.0 { (pa, pb, add(pb, up_b), add(pa, up_a)) } else { (pb, pa, add(pa, up_a), add(pb, up_b)) };
            // u runs right-to-left along the right wall so its boards read the right way round
            let (ua, ub) = if side < 0.0 { (u0, u1) } else { (-u1, -u0) };
            m.face(mat::WALL, [q0, q1, q2, q3], [[ua, vt], [ub, vt], [ub, 0.0], [ua, 0.0]], wc);
            // neon strip along the top (or at road level in tunnels)
            let nh = if tunnel { 0.9 } else { wall_h };
            let na = add(pa, mul(a.up, nh));
            let nb = add(pb, mul(b.up, nh));
            let neon = rgba(0.35, 0.95, 1.0, 1.0);
            m.face(mat::NEON, [na, nb, add(nb, mul(b.up, 0.28)), add(na, mul(a.up, 0.28))], [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]], neon);
            // outside face and deck side
            let (oa, ob) = (edge(a, side, 0.5), edge(b, side, 0.5));
            let dn_a = mul(a.up, -DECK);
            let dn_b = mul(b.up, -DECK);
            let oc = shade([0.55, 0.57, 0.62], mul(a.right, side), 0.55);
            m.face(mat::CONCRETE, [add(oa, dn_a), add(ob, dn_b), add(ob, up_b), add(oa, up_a)],
                   [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]], oc);
            if tunnel {
                // the tunnel's ceiling and lights
                let ca = add(edge(a, -1.0, 0.0), up_a);
                let cb = add(edge(b, -1.0, 0.0), up_b);
                let cc = add(edge(b, 1.0, 0.0), up_b);
                let cd = add(edge(a, 1.0, 0.0), up_a);
                if side > 0.0 {
                    let c = rgba(0.55, 0.55, 0.6, 1.0);
                    let lv = (i % 4) as f32 * 0.25;
                    m.face(mat::GANTRY, [ca, cd, cc, cb], [[0.0, lv], [4.0, lv], [4.0, lv + 0.25], [0.0, lv + 0.25]], c);
                    let roof = rgba(0.3, 0.31, 0.34, 1.0);
                    let h = mul(a.up, 0.6);
                    let hb = mul(b.up, 0.6);
                    m.face(mat::CONCRETE, [add(ca, h), add(cb, hb), add(cc, hb), add(cd, h)], [[0.0, 0.0], [0.0, 1.0], [1.0, 1.0], [1.0, 0.0]], roof);
                }
            }
        }
        // underside
        let under = rgba(0.18, 0.19, 0.24, 1.0);
        let dl_a = add(edge(a, -1.0, 0.5), mul(a.up, -DECK));
        let dr_a = add(edge(a, 1.0, 0.5), mul(a.up, -DECK));
        let dl_b = add(edge(b, -1.0, 0.5), mul(b.up, -DECK));
        let dr_b = add(edge(b, 1.0, 0.5), mul(b.up, -DECK));
        m.face(mat::CONCRETE, [dl_a, dr_a, dr_b, dl_b], [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]], under);

        // support pillars
        if i % 10 == 0 && a.pos[1] > 3.0 {
            let c = a.pos;
            let r = 1.6;
            let f = [a.fwd[0], 0.0, a.fwd[2]];
            let rt = [a.right[0], 0.0, a.right[2]];
            let corner = |x: f32, z: f32| add(add(c, mul(rt, x)), mul(f, z));
            let pts = [corner(-r, -r), corner(r, -r), corner(r, r), corner(-r, r)];
            m.block(mat::CONCRETE, pts, -2.0, a.pos[1] - DECK, [0.6, 0.6, 0.66], 4.0, None);
        }

        // gantries over the track
        if (i % 48 == 0 || a.flags & F_START != 0 && k == 0) && !tunnel {
            gantry(m, a, a.flags & F_START != 0);
        }
    }
}

fn gantry(m: &mut Mesh, s: &Sample, start: bool) {
    let w = s.width * 0.5 + 1.5;
    let h = 9.0;
    let flat_r = norm([s.right[0], 0.0, s.right[2]]);
    let f = norm([s.fwd[0], 0.0, s.fwd[2]]);
    for side in [-1.0f32, 1.0] {
        let c = add(s.pos, mul(s.right, side * w));
        let corner = |x: f32, z: f32| add(add(c, mul(flat_r, x)), mul(f, z));
        let pts = [corner(-0.6, -0.6), corner(0.6, -0.6), corner(0.6, 0.6), corner(-0.6, 0.6)];
        m.block(mat::CONCRETE, pts, s.pos[1] - DECK, s.pos[1] + h + 1.6, [0.75, 0.76, 0.82], 3.0, None);
    }
    // banner across: front and back faces
    let top = s.pos[1] + h + 1.6;
    let bot = s.pos[1] + h;
    let l = add(s.pos, mul(flat_r, -w));
    let r = add(s.pos, mul(flat_r, w));
    let at = |p: V3, y: f32, z: f32| add([p[0], y, p[2]], mul(f, z));
    let reps = (w * 2.0 / 12.0).round().max(1.0);
    let (v0, v1) = if start { (0.5, 1.0) } else { (0.0, 0.5) };
    let col = rgba(1.0, 1.0, 1.0, 1.0);
    for z in [-0.5f32, 0.5] {
        m.face(mat::GANTRY, [at(l, bot, z), at(r, bot, z), at(r, top, z), at(l, top, z)],
               [[0.0, v1], [reps, v1], [reps, v0], [0.0, v0]], col);
    }
    let under = rgba(0.3, 0.3, 0.35, 1.0);
    m.face(mat::CONCRETE, [at(l, bot, -0.5), at(r, bot, -0.5), at(r, bot, 0.5), at(l, bot, 0.5)], [[0.0; 2], [1.0, 0.0], [1.0; 2], [0.0, 1.0]], under);
}

/// The city: buildings placed clear of the track, each owned by the
/// section nearest to it.
fn city(path: &Path) -> Vec<Vec<(V3, f32, f32, f32, u32)>> {
    let mut rng = Rng(0x7A11_D3C5);
    let mut per = vec![Vec::new(); path.sections()];
    let n = path.samples.len();
    let mut placed: Vec<(V3, f32)> = Vec::new();
    for i in (0..n).step_by(5) {
        let s = path.at(i as isize);
        for side in [-1.0f32, 1.0] {
            for row in 0..3 {
                if rng.next() < 0.25 {
                    continue;
                }
                let size = 10.0 + rng.next() * 18.0;
                let off = s.width * 0.5 + 14.0 + size * 0.7 + row as f32 * 38.0 + rng.next() * 16.0;
                let flat_r = norm([s.right[0], 0.0, s.right[2]]);
                let c = add([s.pos[0], 0.0, s.pos[2]], mul(flat_r, side * off));
                // the harbour is south of the start straight
                if c[2] < -45.0 {
                    continue;
                }
                let clear = path.samples.iter().all(|p| {
                    let d = ((p.pos[0] - c[0]).powi(2) + (p.pos[2] - c[2]).powi(2)).sqrt();
                    d > p.width * 0.5 + 8.0 + size * 0.75
                });
                let apart = placed.iter().all(|(q, r)| ((q[0] - c[0]).powi(2) + (q[2] - c[2]).powi(2)).sqrt() > r + size * 0.75 + 4.0);
                if !clear || !apart {
                    continue;
                }
                placed.push((c, size * 0.75));
                // taller downtown (the S-bends and the bridge)
                let downtown = (1.0 - (len(sub(c, [650.0, 0.0, 600.0])) / 500.0)).clamp(0.0, 1.0);
                let h = 14.0 + rng.next() * 30.0 + downtown * downtown * (60.0 + rng.next() * 90.0);
                let angle = rng.next() * std::f32::consts::PI;
                let style = (rng.next() * 4.0) as u32;
                per[i / SECTION_SAMPLES].push((c, size, h, angle, style));
            }
        }
    }
    per
}

fn building(m: &mut Mesh, c: V3, size: f32, h: f32, angle: f32, style: u32) {
    let (sa, ca) = angle.sin_cos();
    let ax = [ca * size * 0.5, 0.0, sa * size * 0.5];
    let az = [-sa * size * 0.5, 0.0, ca * size * 0.5];
    let pts = [sub(sub(c, ax), az), add(sub(c, az), ax), add(add(c, ax), az), add(sub(c, ax), az)];
    let base = match style {
        0 => [0.55, 0.65, 0.85],
        1 => [0.85, 0.78, 0.7],
        2 => [0.75, 0.8, 0.82],
        _ => [0.5, 0.55, 0.65],
    };
    m.block(mat::FACADE, pts, -2.0, h, base, 8.0, Some(mat::CONCRETE));
    // a neon crown on some towers
    if h > 50.0 && style % 2 == 0 {
        let colours = [[1.0, 0.3, 0.7], [0.3, 0.9, 1.0]];
        let nc = colours[(style / 2) as usize % 2];
        let col = rgba(nc[0], nc[1], nc[2], 1.0);
        for k in 0..4 {
            let a = pts[k];
            let b = pts[(k + 1) % 4];
            let out = mul(norm(cross(sub(b, a), [0.0, 1.0, 0.0])), -0.3);
            let (a, b) = (add(a, out), add(b, out));
            m.face(mat::NEON, [[a[0], h - 3.0, a[2]], [b[0], h - 3.0, b[2]], [b[0], h - 2.4, b[2]], [a[0], h - 2.4, a[2]]],
                   [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]], col);
        }
    }
}

pub fn build(path: &Path) -> Vec<Section> {
    let city = city(path);
    (0..path.sections())
        .map(|sec| {
            let mut m = Mesh::new();
            road(&mut m, path, sec * SECTION_SAMPLES);
            for &(c, size, h, angle, style) in &city[sec] {
                building(&mut m, c, size, h, angle, style);
            }
            m.finish()
        })
        .collect()
}
