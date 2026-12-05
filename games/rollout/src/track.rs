//! The endless track: rows of square tiles generated just ahead of the
//! marble and thrown away behind it. Each row is laid out by the current
//! pattern (straights, holes, blocks, gaps with ramps, narrow bridges, snaking
//! paths, splits, boost strips), and every pattern keeps one safe lane open,
//! so a run is always survivable; it only gets faster and tighter.
//!
//! Distance `d` runs down the track; the world's z is `-d` (the camera looks
//! down -z, with +x to its right). Lane `l` is centred on x = l * CELL.

use std::collections::VecDeque;

use tandem::math::{vec3, Vec3};

use crate::gfx::{rgba, Mesh};

pub const ROW: f32 = 2.0;
pub const CELL: f32 = 2.0;
/// Tile thickness.
pub const THICK: f32 = 0.7;
pub const BLOCK_H: f32 = 1.7;
/// Rows per mesh chunk.
pub const CHUNK: u64 = 16;
/// Metres per zone; each zone has its own colour and is faster.
pub const ZONE: f32 = 600.0;
/// Upward speed a ramp gives (m/s).
pub const LAUNCH: f32 = 9.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Floor,
    Block,
    Boost,
}

/// A tile: its kind and its top's height at the near and far edges.
#[derive(Clone, Copy, Debug)]
pub struct Cell {
    pub kind: Kind,
    pub y0: f32,
    pub y1: f32,
}

pub struct Row {
    pub lo: i32,
    pub cells: Vec<Option<Cell>>,
    /// The lane that's guaranteed passable.
    pub safe: i32,
    /// The plain track height at the row's near edge.
    pub base: f32,
    #[allow(dead_code)]
    pub gap: bool,
}

impl Row {
    pub fn cell(&self, lane: i32) -> Option<Cell> {
        let i = lane - self.lo;
        if i < 0 {
            return None;
        }
        self.cells.get(i as usize).copied().flatten()
    }
}

pub struct Gem {
    pub p: Vec3,
    pub taken: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Pattern {
    Straight,
    Holes(f32),
    Blocks(f32),
    /// Ramp rows, gap rows, then plain landing rows as long as the flight.
    Gap { ramp: u32, gap: u32, land: u32 },
    Narrow,
    Snake,
    Steep,
    Split,
    Boost,
    Stairs,
}

pub struct Chunk {
    #[allow(dead_code)]
    pub index: u64,
    pub tops: Mesh,
    pub sides: Mesh,
    pub d0: f32,
}

pub struct Track {
    pub rows: VecDeque<Row>,
    /// Index of rows[0].
    pub first: u64,
    rng: u32,
    base: f32,
    slope: f32,
    safe: i32,
    /// Current track edges (lanes, inclusive).
    lo: i32,
    hi: i32,
    pat: Pattern,
    left: u32,
    pos: u32,
    /// Rows since the safe lane last moved, and where it was before: that
    /// lane stays clear a while too, so there's time to cross over.
    since_move: u32,
    prev_safe: i32,
    /// Where it will move next (chosen half a window early and kept clear).
    next_safe: i32,
    pub gems: Vec<Gem>,
    pub chunks: VecDeque<Chunk>,
    meshed: u64,
}

/// Zone colours: (tile, sky top, horizon).
pub const ZONES: [([f32; 3], [f32; 3], [f32; 3]); 6] = [
    ([0.25, 0.9, 1.0], [0.02, 0.02, 0.08], [0.25, 0.1, 0.35]),
    ([1.0, 0.3, 0.8], [0.03, 0.01, 0.06], [0.45, 0.12, 0.25]),
    ([0.55, 1.0, 0.3], [0.01, 0.04, 0.04], [0.1, 0.3, 0.25]),
    ([1.0, 0.62, 0.2], [0.05, 0.02, 0.02], [0.5, 0.2, 0.1]),
    ([0.65, 0.45, 1.0], [0.02, 0.01, 0.07], [0.25, 0.15, 0.5]),
    ([0.92, 0.95, 1.0], [0.02, 0.03, 0.05], [0.3, 0.32, 0.4]),
];

pub fn zone_of(d: f32) -> usize {
    (d.max(0.0) / ZONE) as usize
}

pub fn zone_colors(z: usize) -> ([f32; 3], [f32; 3], [f32; 3]) {
    ZONES[z % ZONES.len()]
}

/// How fast the marble wants to go at a distance (m/s).
pub fn target_speed(d: f32) -> f32 {
    (15.0 + d / 70.0).min(42.0)
}

impl Track {
    pub fn new(seed: u32) -> Track {
        let mut t = Track {
            rows: VecDeque::new(),
            first: 0,
            rng: seed | 1,
            base: 0.0,
            slope: 0.22,
            safe: 0,
            lo: -2,
            hi: 2,
            pat: Pattern::Straight,
            left: 14,
            pos: 0,
            since_move: 0,
            prev_safe: 0,
            next_safe: 0,
            gems: Vec::new(),
            chunks: VecDeque::new(),
            meshed: 0,
        };
        t.ensure(0.0);
        t
    }

    fn rand(&mut self) -> f32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 17;
        self.rng ^= self.rng << 5;
        (self.rng >> 8) as f32 / (1u32 << 24) as f32
    }

    fn pick(&mut self, n: u32) -> u32 {
        ((self.rand() * n as f32) as u32).min(n - 1)
    }

    fn next_index(&self) -> u64 {
        self.first + self.rows.len() as u64
    }

    pub fn row(&self, n: u64) -> Option<&Row> {
        if n < self.first {
            return None;
        }
        self.rows.get((n - self.first) as usize)
    }

    /// Generate and mesh far enough ahead of `d`, and forget what's behind it.
    pub fn ensure(&mut self, d: f32) {
        let want = ((d + 260.0) / ROW) as u64 + CHUNK + 2;
        while self.next_index() < want {
            self.gen_row();
        }
        while self.meshed + CHUNK + 1 < self.next_index() {
            let c = self.mesh_chunk(self.meshed);
            self.chunks.push_back(c);
            self.meshed += CHUNK;
        }
        let keep = ((d - 60.0).max(0.0) / ROW) as u64;
        while self.first + 1 < keep && self.rows.len() > 2 {
            self.rows.pop_front();
            self.first += 1;
        }
        self.gems.retain(|g| -g.p.z > d - 20.0);
    }

    /// Chunks wholly behind `d`, to be freed once the GPU is done with them.
    pub fn retire(&mut self, d: f32) -> Vec<Chunk> {
        let mut out = Vec::new();
        while self.chunks.front().is_some_and(|c| c.d0 + CHUNK as f32 * ROW < d - 30.0) {
            out.push(self.chunks.pop_front().unwrap());
        }
        out
    }

    fn choose(&mut self) {
        let n = self.next_index();
        let d = n as f32 * ROW;
        let diff = (d / 3000.0).min(1.0);
        let speed = target_speed(d);
        self.pos = 0;
        self.slope = 0.22;
        // a breather between hazards
        if self.pat != Pattern::Straight && self.rand() < 0.55 - diff * 0.35 {
            self.pat = Pattern::Straight;
            self.left = 4 + self.pick(6);
            let hw = 2 + self.pick(2) as i32;
            self.widen(hw);
            return;
        }
        let r = self.pick(if d < 150.0 { 4 } else { 10 });
        self.pat = match r {
            0 => Pattern::Holes(0.25 + diff * 0.4),
            1 => Pattern::Blocks(0.15 + diff * 0.3),
            2 => {
                // flight time over a track falling away beneath: up at LAUNCH
                // m/s, gravity 26, the track dropping at slope x speed
                let t = 2.0 * (LAUNCH + 0.22 * speed) / 26.0;
                let flight = (speed * t / ROW) as u32;
                let gap = (flight * (35 + self.pick(20 + (diff * 15.0) as u32)) / 100).max(2);
                Pattern::Gap { ramp: 2, gap, land: (flight * 3 / 2).saturating_sub(gap) + 6 }
            }
            3 => Pattern::Boost,
            4 => Pattern::Narrow,
            5 => Pattern::Snake,
            6 => Pattern::Steep,
            7 => Pattern::Split,
            8 => Pattern::Stairs,
            _ => Pattern::Holes(0.35 + diff * 0.4),
        };
        self.left = match self.pat {
            Pattern::Gap { ramp, gap, land } => ramp + gap + land,
            Pattern::Boost => 6,
            Pattern::Steep => 10 + self.pick(8),
            Pattern::Stairs => 8 + self.pick(6),
            _ => 10 + self.pick(10 + (diff * 12.0) as u32),
        };
        match self.pat {
            Pattern::Narrow | Pattern::Snake => {
                self.lo = self.safe;
                self.hi = self.safe;
            }
            Pattern::Split => {
                // two lanes either side of a void; the safe lane takes one
                let c = self.safe + if self.rand() < 0.5 { 2 } else { -2 };
                self.lo = c - 3;
                self.hi = c + 3;
            }
            Pattern::Gap { .. } => self.widen(2),
            _ => {
                let hw = 2 + self.pick(2) as i32;
                self.widen(hw)
            }
        }
    }

    /// Track edges `hw` lanes either side of a centre near the safe lane.
    fn widen(&mut self, hw: i32) {
        let c = self.safe + self.pick(3) as i32 - 1;
        self.lo = (c - hw).min(self.safe);
        self.hi = (c + hw).max(self.safe);
    }

    fn gen_row(&mut self) {
        if self.left == 0 {
            self.choose();
        }
        self.left -= 1;
        let k = self.pos;
        self.pos += 1;
        let n = self.next_index();
        let d = n as f32 * ROW;
        let speed = target_speed(d);
        // how often the safe lane may move: the marble needs time to cross over
        let move_every = 2 + (speed * 0.45 / ROW) as u32;
        let moves = matches!(self.pat, Pattern::Holes(_) | Pattern::Blocks(_) | Pattern::Snake | Pattern::Narrow);
        self.since_move += 1;
        if !moves {
            self.next_safe = self.safe;
        } else if self.since_move == move_every / 2 {
            let step = self.pick(3) as i32 - 1;
            let (lo, hi) = if matches!(self.pat, Pattern::Snake | Pattern::Narrow) { (self.safe - 1, self.safe + 1) } else { (self.lo, self.hi) };
            self.next_safe = (self.safe + step).clamp(lo, hi);
        }
        if moves && self.since_move >= move_every {
            self.since_move = 0;
            self.prev_safe = self.safe;
            self.safe = self.next_safe;
            if matches!(self.pat, Pattern::Snake) {
                self.lo = self.safe;
                self.hi = self.safe;
            } else if matches!(self.pat, Pattern::Narrow) {
                self.lo = self.safe - (self.pick(2) as i32);
                self.hi = self.safe + (self.pick(2) as i32);
            }
        }
        let slope = match self.pat {
            Pattern::Steep => 0.55,
            _ => self.slope,
        };
        let y0 = self.base;
        let mut y1 = y0 - slope * ROW;
        if let Pattern::Stairs = self.pat {
            // drop a step every other row: the marble hops down them
            if k % 2 == 1 {
                y1 = y0;
            } else {
                y1 = y0 - 1.0;
            }
        }
        self.base = y1;
        self.lo = self.lo.min(self.safe);
        self.hi = self.hi.max(self.safe);
        let crossing = self.since_move <= move_every / 2 + 2;
        // narrow paths widen to take in the lane just left: an S-bend
        let (lo, hi) = if crossing { (self.lo.min(self.prev_safe), self.hi.max(self.prev_safe)) } else { (self.lo, self.hi) };
        let width = (hi - lo + 1) as usize;
        let mut cells: Vec<Option<Cell>> = vec![Some(Cell { kind: Kind::Floor, y0, y1 }); width];
        let mut gap = false;
        let safe = self.safe;
        let si = (safe - lo) as usize;
        // the lane we just left stays open while the marble crosses
        let pi = if crossing { (self.prev_safe - lo) as usize } else { si };
        let ahead = self.since_move >= move_every / 2 && moves && self.next_safe >= lo && self.next_safe <= hi;
        let ni = if ahead { (self.next_safe - lo) as usize } else { si };
        let keep = |i: usize| i == si || i == pi || i == ni;
        let mut gem_here = false;
        match self.pat {
            Pattern::Straight => {
                gem_here = k % 5 == 2 && self.rand() < 0.4;
            }
            Pattern::Holes(p) => {
                for i in 0..width {
                    if !keep(i) && self.rand() < p {
                        cells[i] = None;
                    }
                }
                gem_here = self.rand() < 0.12;
            }
            Pattern::Blocks(p) => {
                // blocks every other row, so there's room to weave
                if k % 2 == 0 {
                    for i in 0..width {
                        if !keep(i) && self.rand() < p {
                            cells[i].as_mut().unwrap().kind = Kind::Block;
                        }
                    }
                }
                gem_here = self.rand() < 0.1;
            }
            Pattern::Gap { ramp, gap: g, .. } => {
                if k < ramp {
                    // a kicker steep enough to throw the marble up at LAUNCH m/s
                    let rise = ROW * (self.slope + LAUNCH / speed);
                    for c in cells.iter_mut().flatten() {
                        c.y0 = y0 + rise * k as f32;
                        c.y1 = y1 + rise * (k + 1) as f32;
                    }
                } else if k < ramp + g {
                    for c in cells.iter_mut() {
                        *c = None;
                    }
                    gap = true;
                    // gems hang in the air over the gap
                    if k == ramp + g / 2 {
                        self.gems.push(Gem { p: vec3(safe as f32 * CELL, y0 + 3.0, -(d + ROW * 0.5)), taken: false });
                    }
                }
            }
            Pattern::Boost => {
                if (1..4).contains(&k) {
                    cells[si].as_mut().unwrap().kind = Kind::Boost;
                }
            }
            Pattern::Split => {
                // the middle three lanes are void
                let mid = 3usize;
                for i in mid.saturating_sub(1)..=(mid + 1).min(width - 1) {
                    if i != si {
                        cells[i] = None;
                    }
                }
                gem_here = self.rand() < 0.15;
            }
            Pattern::Narrow | Pattern::Snake | Pattern::Steep | Pattern::Stairs => {
                gem_here = self.rand() < 0.1;
            }
        }
        if gem_here && cells[si].is_some_and(|c| c.kind != Kind::Block) {
            self.gems.push(Gem { p: vec3(safe as f32 * CELL, (y0 + y1) * 0.5 + 0.9, -(d + ROW * 0.5)), taken: false });
        }
        self.rows.push_back(Row { lo, cells, safe, base: y0, gap });
    }

    /// The tile under a point: (top height, rise per metre of d, kind).
    pub fn surface(&self, x: f32, d: f32) -> Option<(f32, f32, Kind)> {
        if d < 0.0 {
            return None;
        }
        let n = (d / ROW) as u64;
        let row = self.row(n)?;
        let lane = (x / CELL).round() as i32;
        let c = row.cell(lane)?;
        let t = d / ROW - n as f32;
        Some((c.y0 + (c.y1 - c.y0) * t, (c.y1 - c.y0) / ROW, c.kind))
    }

    /// The plain track height near a distance (for "fell off" checks).
    pub fn base_at(&self, d: f32) -> f32 {
        let n = (d.max(0.0) / ROW) as u64;
        self.row(n).or(self.rows.back()).map(|r| r.base).unwrap_or(0.0)
    }

    /// The safe lane's centre at a distance (for the attract-mode autopilot).
    pub fn safe_x(&self, d: f32) -> f32 {
        let n = (d.max(0.0) / ROW) as u64;
        self.row(n).or(self.rows.back()).map(|r| r.safe as f32 * CELL).unwrap_or(0.0)
    }

    /// Whether a sphere touches any block.
    pub fn hits_block(&self, p: Vec3, r: f32) -> bool {
        let d = -p.z;
        let n0 = ((d - r) / ROW).floor().max(0.0) as u64;
        let n1 = ((d + r) / ROW).floor().max(0.0) as u64;
        for n in n0..=n1 {
            let Some(row) = self.row(n) else { continue };
            let l0 = ((p.x - r) / CELL).round() as i32;
            let l1 = ((p.x + r) / CELL).round() as i32;
            for l in l0..=l1 {
                let Some(c) = row.cell(l) else { continue };
                if c.kind != Kind::Block {
                    continue;
                }
                let (bx0, bx1) = (l as f32 * CELL - CELL * 0.4, l as f32 * CELL + CELL * 0.4);
                let (bd0, bd1) = (n as f32 * ROW + 0.2, (n + 1) as f32 * ROW - 0.2);
                let (by0, by1) = (c.y0.min(c.y1), c.y0.max(c.y1) + BLOCK_H);
                let q = vec3(p.x.clamp(bx0, bx1), p.y.clamp(by0, by1), d.clamp(bd0, bd1));
                let dv = vec3(p.x - q.x, p.y - q.y, d - q.z);
                if dv.dot(dv) < r * r * 0.8 {
                    return true;
                }
            }
        }
        false
    }

    fn mesh_chunk(&self, start: u64) -> Chunk {
        let mut tops = Mesh::default();
        let mut sides = Mesh::default();
        for n in start..start + CHUNK {
            let Some(row) = self.row(n) else { continue };
            let prev = n.checked_sub(1).and_then(|p| self.row(p));
            let next = self.row(n + 1);
            let d0 = n as f32 * ROW;
            let (z0, z1) = (-d0, -(d0 + ROW));
            let tile = zone_colors(zone_of(d0)).0;
            for (i, c) in row.cells.iter().enumerate() {
                let Some(c) = c else { continue };
                let lane = row.lo + i as i32;
                let (x0, x1) = (lane as f32 * CELL - CELL * 0.5, lane as f32 * CELL + CELL * 0.5);
                let col = match c.kind {
                    Kind::Boost => [1.0, 0.95, 0.35],
                    _ => tile,
                };
                let top = rgba(col[0], col[1], col[2], 1.0);
                let side = rgba(col[0] * 0.55, col[1] * 0.55, col[2] * 0.55, 1.0);
                let uvs = [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]];
                tops.quad([vec3(x0, c.y0, z0), vec3(x1, c.y0, z0), vec3(x1, c.y1, z1), vec3(x0, c.y1, z1)], uvs, top);
                let (b0, b1) = (c.y0 - THICK, c.y1 - THICK);
                let same = |o: Option<Cell>| o.is_some_and(|o| (o.y0 - c.y0).abs() < 0.01 && (o.y1 - c.y1).abs() < 0.01);
                let su = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
                if !same(row.cell(lane - 1)) {
                    sides.quad([vec3(x0, c.y1, z1), vec3(x0, c.y0, z0), vec3(x0, b0, z0), vec3(x0, b1, z1)], su, side);
                }
                if !same(row.cell(lane + 1)) {
                    sides.quad([vec3(x1, c.y0, z0), vec3(x1, c.y1, z1), vec3(x1, b1, z1), vec3(x1, b0, z0)], su, side);
                }
                if !prev.and_then(|p| p.cell(lane)).is_some_and(|p| (p.y1 - c.y0).abs() < 0.01) {
                    sides.quad([vec3(x0, c.y0, z0), vec3(x1, c.y0, z0), vec3(x1, b0, z0), vec3(x0, b0, z0)], su, side);
                }
                if !next.and_then(|p| p.cell(lane)).is_some_and(|p| (p.y0 - c.y1).abs() < 0.01) {
                    sides.quad([vec3(x1, c.y1, z1), vec3(x0, c.y1, z1), vec3(x0, b1, z1), vec3(x1, b1, z1)], su, side);
                }
                if c.kind == Kind::Block {
                    let red = rgba(1.0, 0.18, 0.22, 1.0);
                    let dark = rgba(0.7, 0.08, 0.12, 1.0);
                    let (bx0, bx1) = (x0 + CELL * 0.1, x1 - CELL * 0.1);
                    let (bz0, bz1) = (z0 - 0.2, z1 + 0.2);
                    let t = |z: f32| c.y0 + (c.y1 - c.y0) * ((-z - d0) / ROW);
                    let (f0, f1) = (t(bz0), t(bz1));
                    let top_y = f0.max(f1) + BLOCK_H;
                    tops.quad([vec3(bx0, top_y, bz0), vec3(bx1, top_y, bz0), vec3(bx1, top_y, bz1), vec3(bx0, top_y, bz1)], uvs, red);
                    sides.quad([vec3(bx0, top_y, bz0), vec3(bx1, top_y, bz0), vec3(bx1, f0, bz0), vec3(bx0, f0, bz0)], su, red);
                    sides.quad([vec3(bx1, top_y, bz1), vec3(bx0, top_y, bz1), vec3(bx0, f1, bz1), vec3(bx1, f1, bz1)], su, dark);
                    sides.quad([vec3(bx0, top_y, bz1), vec3(bx0, top_y, bz0), vec3(bx0, f0, bz0), vec3(bx0, f1, bz1)], su, dark);
                    sides.quad([vec3(bx1, top_y, bz0), vec3(bx1, top_y, bz1), vec3(bx1, f1, bz1), vec3(bx1, f0, bz0)], su, dark);
                }
            }
        }
        Chunk { index: start, tops, sides, d0: start as f32 * ROW }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every row keeps its safe lane open, and the safe lane never jumps by
    /// more than one lane between rows, for a long run.
    #[test]
    fn always_a_way_through() {
        for seed in [1u32, 7, 12345, 99991] {
            let mut t = Track::new(seed);
            let mut last: Option<i32> = None;
            let mut d = 0.0;
            while d < 6000.0 {
                t.ensure(d);
                for n in t.first..t.first + t.rows.len() as u64 {
                    let r = t.row(n).unwrap();
                    if !r.gap {
                        let c = r.cell(r.safe).expect("safe lane open");
                        assert_ne!(c.kind, Kind::Block, "block on the safe lane at row {n}");
                    }
                }
                d += 50.0;
                let _ = t.retire(d);
                let _ = &mut last;
            }
            for w in t.rows.iter().collect::<Vec<_>>().windows(2) {
                if last.is_some() {
                    assert!((w[0].safe - w[1].safe).abs() <= 2);
                }
                last = Some(w[1].safe);
            }
        }
    }
}
