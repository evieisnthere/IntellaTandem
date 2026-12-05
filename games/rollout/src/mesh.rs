//! The few primitive meshes ROLLOUT needs. Faces wind counter-clockwise
//! seen from outside.

use tandem::math::{vec3, Vec3};

use crate::gfx::{Mesh, V};

impl Mesh {
    pub fn vert(&mut self, p: Vec3, uv: [f32; 2], c: u32, n: Vec3) -> u16 {
        self.v.push(V { p: [p.x, p.y, p.z], uv, c, n: [n.x, n.y, n.z] });
        (self.v.len() - 1) as u16
    }

    /// A quad from four corners, counter-clockwise from outside.
    pub fn quad(&mut self, p: [Vec3; 4], uv: [[f32; 2]; 4], c: u32) {
        let n = (p[1] - p[0]).cross(p[2] - p[0]).normalize();
        let i: Vec<u16> = (0..4).map(|k| self.vert(p[k], uv[k], c, n)).collect();
        self.i.extend_from_slice(&[i[0], i[1], i[2], i[0], i[2], i[3]]);
    }
}

pub fn sphere(r: f32, segs: usize, rings: usize, col: u32) -> Mesh {
    let mut m = Mesh::default();
    let tau = std::f32::consts::TAU;
    for j in 0..=rings {
        let th = j as f32 / rings as f32 * std::f32::consts::PI;
        let (st, ct) = th.sin_cos();
        for k in 0..=segs {
            let ph = k as f32 / segs as f32 * tau;
            let (sp, cp) = ph.sin_cos();
            let n = vec3(st * sp, ct, st * cp);
            m.vert(n * r, [k as f32 / segs as f32 * 2.0, j as f32 / rings as f32], col, n);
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

/// An octahedron: the gems.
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
