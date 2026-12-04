//! Primitive meshes: boxes, cylinders (three sides make a triangular
//! prism), spheres and ellipsoids, octahedra. Faces wind counter-clockwise
//! seen from outside.

use tandem::math::{vec3, Mat4, Vec3};

use crate::gfx::{Mesh, V};

/// Texture mapping for a primitive: world-space tiling for the sides, and
/// optionally a fixed atlas region for the top.
#[derive(Clone, Copy)]
pub struct Map {
    /// Texture repeats per metre.
    pub scale: f32,
    /// Top face: (u0, v0, u1, v1) stretched over it, or tiled when None.
    pub top: Option<[f32; 4]>,
}

pub const TILE: Map = Map { scale: 0.25, top: None };

impl Mesh {
    fn vert(&mut self, p: Vec3, uv: [f32; 2], c: u32, n: Vec3) -> u16 {
        self.v.push(V { p: [p.x, p.y, p.z], uv, c, n: [n.x, n.y, n.z] });
        (self.v.len() - 1) as u16
    }

    /// A quad from four corners, counter-clockwise from outside.
    pub fn quad(&mut self, p: [Vec3; 4], uv: [[f32; 2]; 4], c: u32) {
        let n = (p[1] - p[0]).cross(p[2] - p[0]).normalize();
        let i: Vec<u16> = (0..4).map(|k| self.vert(p[k], uv[k], c, n)).collect();
        self.i.extend_from_slice(&[i[0], i[1], i[2], i[0], i[2], i[3]]);
    }

    pub fn transform(&mut self, m: &Mat4) {
        let r = &m.0;
        for v in &mut self.v {
            let p = m.transform(vec3(v.p[0], v.p[1], v.p[2]));
            let n = vec3(
                r[0][0] * v.n[0] + r[0][1] * v.n[1] + r[0][2] * v.n[2],
                r[1][0] * v.n[0] + r[1][1] * v.n[1] + r[1][2] * v.n[2],
                r[2][0] * v.n[0] + r[2][1] * v.n[1] + r[2][2] * v.n[2],
            )
            .normalize();
            v.p = [p.x, p.y, p.z];
            v.n = [n.x, n.y, n.z];
        }
    }

    pub fn tint(&mut self, c: u32) {
        for v in &mut self.v {
            v.c = c;
        }
    }
}

/// A box from its top-centre (`top`), half sizes x/z and height, around
/// the origin of its own frame. Sides tile in world units.
pub fn cuboid(top: Vec3, hx: f32, hz: f32, h: f32, c: u32, map: Map) -> Mesh {
    let mut m = Mesh::default();
    let (x0, x1, z0, z1, y0, y1) = (top.x - hx, top.x + hx, top.z - hz, top.z + hz, top.y - h, top.y);
    let s = map.scale;
    let p = |x: f32, y: f32, z: f32| vec3(x, y, z);
    // top
    let uv = match map.top {
        Some([u0, v0, u1, v1]) => [[u0, v1], [u1, v1], [u1, v0], [u0, v0]],
        None => [[x0 * s, z1 * s], [x1 * s, z1 * s], [x1 * s, z0 * s], [x0 * s, z0 * s]],
    };
    m.quad([p(x0, y1, z1), p(x1, y1, z1), p(x1, y1, z0), p(x0, y1, z0)], uv, c);
    // bottom
    m.quad([p(x0, y0, z0), p(x1, y0, z0), p(x1, y0, z1), p(x0, y0, z1)], [[x0 * s, z0 * s], [x1 * s, z0 * s], [x1 * s, z1 * s], [x0 * s, z1 * s]], c);
    // +z, -z
    m.quad([p(x0, y0, z1), p(x1, y0, z1), p(x1, y1, z1), p(x0, y1, z1)], [[x0 * s, -y0 * s], [x1 * s, -y0 * s], [x1 * s, -y1 * s], [x0 * s, -y1 * s]], c);
    m.quad([p(x1, y0, z0), p(x0, y0, z0), p(x0, y1, z0), p(x1, y1, z0)], [[-x1 * s, -y0 * s], [-x0 * s, -y0 * s], [-x0 * s, -y1 * s], [-x1 * s, -y1 * s]], c);
    // +x, -x
    m.quad([p(x1, y0, z1), p(x1, y0, z0), p(x1, y1, z0), p(x1, y1, z1)], [[-z1 * s, -y0 * s], [-z0 * s, -y0 * s], [-z0 * s, -y1 * s], [-z1 * s, -y1 * s]], c);
    m.quad([p(x0, y0, z0), p(x0, y0, z1), p(x0, y1, z1), p(x0, y1, z0)], [[z0 * s, -y0 * s], [z1 * s, -y0 * s], [z1 * s, -y1 * s], [z0 * s, -y1 * s]], c);
    m
}

/// A vertical cylinder (or prism) from its top-centre. With `polar_top`
/// the top is mapped as a disc (u, v = 0.5 + 0.5 cos/sin).
pub fn cylinder(top: Vec3, r: f32, h: f32, segs: usize, c: u32, map: Map, polar_top: bool, bottom: bool) -> Mesh {
    let mut m = Mesh::default();
    let s = map.scale;
    let tau = std::f32::consts::TAU;
    let ring = |k: usize| {
        let a = k as f32 / segs as f32 * tau;
        (a.cos(), a.sin())
    };
    // sides: one quad per segment, smooth normals for round, flat for prisms
    let smooth = segs > 6;
    let circ = tau * r;
    for k in 0..segs {
        let (c0, s0) = ring(k);
        let (c1, s1) = ring(k + 1);
        let p = |cx: f32, sz: f32, y: f32| vec3(top.x + cx * r, y, top.z + sz * r);
        let (u0, u1) = (k as f32 / segs as f32 * circ * s, (k + 1) as f32 / segs as f32 * circ * s);
        let (yb, yt) = (top.y - h, top.y);
        // counter-clockwise from outside: going around -angle direction
        let quad = [p(c1, s1, yb), p(c0, s0, yb), p(c0, s0, yt), p(c1, s1, yt)];
        let uv = [[u1, h * s], [u0, h * s], [u0, 0.0], [u1, 0.0]];
        if smooth {
            let ns = [vec3(c1, 0.0, s1), vec3(c0, 0.0, s0), vec3(c0, 0.0, s0), vec3(c1, 0.0, s1)];
            let base = m.v.len() as u16;
            for q in 0..4 {
                m.vert(quad[q], uv[q], c, ns[q]);
            }
            m.i.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
        } else {
            m.quad(quad, uv, c);
        }
    }
    // caps
    let cap = |m: &mut Mesh, y: f32, up: bool| {
        let n = if up { Vec3::UP } else { -Vec3::UP };
        let uvf = |cx: f32, sz: f32| {
            if polar_top && up {
                match map.top {
                    Some([u0, v0, u1, v1]) => [u0 + (u1 - u0) * (0.5 + 0.5 * cx), v0 + (v1 - v0) * (0.5 + 0.5 * sz)],
                    None => [0.5 + 0.5 * cx, 0.5 + 0.5 * sz],
                }
            } else {
                [(top.x + cx * r) * s, (top.z + sz * r) * s]
            }
        };
        let centre = m.vert(vec3(top.x, y, top.z), uvf(0.0, 0.0), c, n);
        let first = m.v.len() as u16;
        for k in 0..segs {
            let (cx, sz) = ring(k);
            m.vert(vec3(top.x + cx * r, y, top.z + sz * r), uvf(cx, sz), c, n);
        }
        for k in 0..segs as u16 {
            let a = first + k;
            let b = first + (k + 1) % segs as u16;
            if up {
                m.i.extend_from_slice(&[centre, b, a]);
            } else {
                m.i.extend_from_slice(&[centre, a, b]);
            }
        }
    };
    cap(&mut m, top.y, true);
    if bottom {
        cap(&mut m, top.y - h, false);
    }
    m
}

/// An ellipsoid around `c` with radii (a, b, cz). UVs wrap around (u) and
/// run top to bottom (v).
pub fn ellipsoid(centre: Vec3, rad: Vec3, segs: usize, rings: usize, col: u32) -> Mesh {
    let mut m = Mesh::default();
    let tau = std::f32::consts::TAU;
    for j in 0..=rings {
        let th = j as f32 / rings as f32 * std::f32::consts::PI;
        let (st, ct) = th.sin_cos();
        for k in 0..=segs {
            let ph = k as f32 / segs as f32 * tau;
            let (sp, cp) = ph.sin_cos();
            let unit = vec3(st * sp, ct, st * cp);
            let p = vec3(centre.x + unit.x * rad.x, centre.y + unit.y * rad.y, centre.z + unit.z * rad.z);
            let n = vec3(unit.x / rad.x, unit.y / rad.y, unit.z / rad.z).normalize();
            m.vert(p, [k as f32 / segs as f32, j as f32 / rings as f32], col, n);
        }
    }
    let row = segs as u16 + 1;
    for j in 0..rings as u16 {
        for k in 0..segs as u16 {
            let a = j * row + k;
            let b = a + row;
            m.i.extend_from_slice(&[a, b, a + 1, a + 1, b, b + 1]);
        }
    }
    m
}

pub fn sphere(centre: Vec3, r: f32, segs: usize, rings: usize, col: u32) -> Mesh {
    ellipsoid(centre, vec3(r, r, r), segs, rings, col)
}

/// The front of a sphere (around +z) as a separate patch, with uvs spread
/// over an atlas cell (u0..u1, v0..v1): Pip's visor.
pub fn visor(centre: Vec3, r: f32, half_w: f32, half_h: f32, uv: [f32; 4], col: u32) -> Mesh {
    let mut m = Mesh::default();
    let (nx, ny) = (10usize, 7usize);
    for j in 0..=ny {
        for i in 0..=nx {
            let (fx, fy) = (i as f32 / nx as f32, j as f32 / ny as f32);
            let yaw = (fx * 2.0 - 1.0) * half_w;
            let pitch = (1.0 - fy * 2.0) * half_h;
            let d = vec3(yaw.sin() * pitch.cos(), pitch.sin(), yaw.cos() * pitch.cos());
            m.vert(centre + d * r, [uv[0] + (uv[2] - uv[0]) * fx, uv[1] + (uv[3] - uv[1]) * fy], col, d);
        }
    }
    let row = nx as u16 + 1;
    for j in 0..ny as u16 {
        for i in 0..nx as u16 {
            let a = j * row + i;
            let b = a + row;
            m.i.extend_from_slice(&[a, b, a + 1, a + 1, b, b + 1]);
        }
    }
    m
}

/// An octahedron (the Bits).
pub fn octahedron(r: f32, h: f32, col: u32) -> Mesh {
    let mut m = Mesh::default();
    let tip = [vec3(0.0, h, 0.0), vec3(0.0, -h, 0.0)];
    let eq = [vec3(r, 0.0, 0.0), vec3(0.0, 0.0, -r), vec3(-r, 0.0, 0.0), vec3(0.0, 0.0, r)];
    for k in 0..4 {
        let (a, b) = (eq[k], eq[(k + 1) % 4]);
        for (t, up) in [(tip[0], true), (tip[1], false)] {
            let tri = if up { [a, b, t] } else { [b, a, t] };
            let n = (tri[1] - tri[0]).cross(tri[2] - tri[0]).normalize();
            let base = m.v.len() as u16;
            for (q, p) in tri.iter().enumerate() {
                m.vert(*p, [q as f32 * 0.5, if q == 2 { 0.0 } else { 1.0 }], col, n);
            }
            m.i.extend_from_slice(&[base, base + 1, base + 2]);
        }
    }
    m
}

/// A flat quad facing up, for floor decals (traces, pads).
pub fn decal(centre: Vec3, hx: f32, hz: f32, col: u32, uv: [f32; 4]) -> Mesh {
    let mut m = Mesh::default();
    let (x0, x1, z0, z1, y) = (centre.x - hx, centre.x + hx, centre.z - hz, centre.z + hz, centre.y);
    m.quad(
        [vec3(x0, y, z1), vec3(x1, y, z1), vec3(x1, y, z0), vec3(x0, y, z0)],
        [[uv[0], uv[3]], [uv[2], uv[3]], [uv[2], uv[1]], [uv[0], uv[1]]],
        col,
    );
    m
}

/// A glowing line on the floor from a to b (for additive passes).
pub fn strip(a: Vec3, b: Vec3, w: f32, col: u32) -> Mesh {
    let mut m = Mesh::default();
    let d = (b - a).normalize();
    let side = vec3(-d.z, 0.0, d.x) * (w * 0.5);
    let len = (b - a).length();
    m.quad([a - side, a + side, b + side, b - side], [[0.0, 0.0], [1.0, 0.0], [1.0, len], [0.0, len]], col);
    m
}

/// A ramp around its top-centre: the top rises `rise` along +z.
pub fn ramp(hx: f32, hz: f32, h: f32, rise: f32, c: u32, map: Map) -> Mesh {
    let mut m = Mesh::default();
    let s = map.scale;
    let (y0, y1) = (-rise * 0.5, rise * 0.5);
    let yb = -rise.abs() * 0.5 - h;
    let p = |x: f32, y: f32, z: f32| vec3(x, y, z);
    let len = (4.0 * hz * hz + rise * rise).sqrt();
    // top, sloped
    m.quad([p(-hx, y1, hz), p(hx, y1, hz), p(hx, y0, -hz), p(-hx, y0, -hz)], [[-hx * s, 0.0], [hx * s, 0.0], [hx * s, len * s], [-hx * s, len * s]], c);
    // bottom
    m.quad([p(-hx, yb, -hz), p(hx, yb, -hz), p(hx, yb, hz), p(-hx, yb, hz)], [[0.0, 0.0], [hx * s, 0.0], [hx * s, hz * s], [0.0, hz * s]], c);
    // ends
    m.quad([p(-hx, yb, hz), p(hx, yb, hz), p(hx, y1, hz), p(-hx, y1, hz)], [[-hx * s, -yb * s], [hx * s, -yb * s], [hx * s, -y1 * s], [-hx * s, -y1 * s]], c);
    m.quad([p(hx, yb, -hz), p(-hx, yb, -hz), p(-hx, y0, -hz), p(hx, y0, -hz)], [[hx * s, -yb * s], [-hx * s, -yb * s], [-hx * s, -y0 * s], [hx * s, -y0 * s]], c);
    // sides (trapezoids as quads)
    m.quad([p(hx, yb, hz), p(hx, yb, -hz), p(hx, y0, -hz), p(hx, y1, hz)], [[-hz * s, -yb * s], [hz * s, -yb * s], [hz * s, -y0 * s], [-hz * s, -y1 * s]], c);
    m.quad([p(-hx, yb, -hz), p(-hx, yb, hz), p(-hx, y1, hz), p(-hx, y0, -hz)], [[-hz * s, -yb * s], [hz * s, -yb * s], [hz * s, -y1 * s], [-hz * s, -y0 * s]], c);
    m
}

/// A solid's mesh around its own top-centre (no yaw).
pub fn solid(shape: crate::world::Shape, color: u32, map: Map) -> Mesh {
    use crate::world::Shape;
    match shape {
        Shape::Box { hx, hz, h } => cuboid(Vec3::ZERO, hx, hz, h, color, map),
        Shape::Cyl { r, h, segs } => {
            let polar = map.top.is_some() || segs > 30;
            cylinder(Vec3::ZERO, r, h, segs as usize, color, map, polar, true)
        }
        Shape::Ramp { hx, hz, h, rise } => ramp(hx, hz, h, rise, color, map),
    }
}
