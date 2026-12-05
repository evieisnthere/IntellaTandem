//! Music visualisers for the CD player, fed by what the mixer actually
//! played (not a fake animation): a 2048-point FFT for the spectrum and
//! beat, and the raw stereo signal for the oscilloscope.
//!
//! Modes: Spectrum (the front panel's VFD as a wall of segments), Phosphor
//! (an XY oscilloscope with afterglow), Halo (the disc in a ring of light)
//! and Horizon (the spectrum's history as ridges running to the horizon).

use tiny_skia::{BlendMode, FilterQuality, Pixmap, PixmapPaint, Transform};

use crate::cdscreen::VFD;
use crate::gfx::{self, Rgba};

const N: usize = 2048;
pub const BANDS: usize = 48;
const HISTORY: usize = 40;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode {
    Spectrum,
    Phosphor,
    Halo,
    Horizon,
}

impl Mode {
    pub const ALL: [Mode; 4] = [Mode::Spectrum, Mode::Phosphor, Mode::Halo, Mode::Horizon];

    pub fn name(self) -> &'static str {
        match self {
            Mode::Spectrum => "Spectrum",
            Mode::Phosphor => "Phosphor",
            Mode::Halo => "Halo",
            Mode::Horizon => "Horizon",
        }
    }

    pub fn step(self, d: i32) -> Mode {
        let i = Mode::ALL.iter().position(|&m| m == self).unwrap_or(0) as i32;
        Mode::ALL[(i + d).rem_euclid(Mode::ALL.len() as i32) as usize]
    }
}

/// The controller's four face-key colours, used across the spectrum.
const KEYS: [Rgba; 4] = [Rgba(90, 232, 214, 255), Rgba(255, 190, 90, 255), Rgba(255, 120, 110, 255), Rgba(170, 130, 255, 255)];

fn mix(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round().clamp(0.0, 255.0) as u8;
    Rgba(l(a.0, b.0), l(a.1, b.1), l(a.2, b.2), l(a.3, b.3))
}

/// Colour for a position 0..1 across the spectrum: teal, amber, coral, violet.
pub fn hue(t: f32) -> Rgba {
    let t = t.clamp(0.0, 1.0) * 3.0;
    let i = (t as usize).min(2);
    mix(KEYS[i], KEYS[i + 1], t - i as f32)
}

/// In-place radix-2 FFT.
fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let ang = -2.0 * std::f32::consts::PI / len as f32;
        let (wr, wi) = (ang.cos(), ang.sin());
        for start in (0..n).step_by(len) {
            let (mut cr, mut ci) = (1.0f32, 0.0f32);
            for k in 0..len / 2 {
                let (a, b) = (start + k, start + k + len / 2);
                let (tr, ti) = (re[b] * cr - im[b] * ci, re[b] * ci + im[b] * cr);
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
                let nr = cr * wr - ci * wi;
                ci = cr * wi + ci * wr;
                cr = nr;
            }
        }
        len <<= 1;
    }
}

struct Spark {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    life: f32,
    c: Rgba,
}

pub struct Visualiser {
    pub mode: Mode,
    /// Smoothed band levels 0..1 and their falling peak caps.
    pub bands: [f32; BANDS],
    peaks: [f32; BANDS],
    peak_hold: [f32; BANDS],
    history: Vec<[f32; BANDS]>,
    hist_t: f32,
    /// Latest raw stereo frames (for the scope).
    wave: Vec<[f32; 2]>,
    /// Bass energy against its running average: >1 on a beat.
    bass_avg: f32,
    pub beat: f32,
    pub energy: f32,
    pub time: f32,
    spin: f32,
    sparks: Vec<Spark>,
    trail: Pixmap,
    rng: u32,
    /// Album art for the disc label, when known.
    pub art: Option<Pixmap>,
}

impl Visualiser {
    pub fn new() -> Visualiser {
        Visualiser {
            mode: Mode::Spectrum,
            bands: [0.0; BANDS],
            peaks: [0.0; BANDS],
            peak_hold: [0.0; BANDS],
            history: Vec::new(),
            hist_t: 0.0,
            wave: Vec::new(),
            bass_avg: 0.0,
            beat: 0.0,
            energy: 0.0,
            time: 0.0,
            spin: 0.0,
            sparks: Vec::new(),
            trail: Pixmap::new(640, 480).unwrap(),
            rng: 0x2003_1114,
            art: None,
        }
    }

    fn rand(&mut self) -> f32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 17;
        self.rng ^= self.rng << 5;
        (self.rng as f32 / u32::MAX as f32).clamp(0.0, 1.0)
    }

    /// Feeds the latest played frames (any length; the newest N are used).
    pub fn update(&mut self, dt: f32, frames: &[[f32; 2]], rate: f32, playing: bool) {
        self.time += dt;
        let mut target = [0.0f32; BANDS];
        let mut bass = 0.0;
        if playing && frames.len() >= 256 {
            let take = &frames[frames.len().saturating_sub(N)..];
            let mut re = vec![0.0f32; N];
            let mut im = vec![0.0f32; N];
            let off = N - take.len();
            for (i, f) in take.iter().enumerate() {
                let k = off + i;
                let w = 0.5 - 0.5 * (2.0 * std::f32::consts::PI * k as f32 / (N - 1) as f32).cos();
                re[k] = (f[0] + f[1]) * 0.5 * w;
            }
            fft(&mut re, &mut im);
            let rate = if rate > 0.0 { rate } else { 48_000.0 };
            let bin_hz = rate / N as f32;
            // log-spaced bands, 40 Hz .. 16 kHz
            let (lo, hi) = (40.0f32, 16_000.0f32);
            for (b, t) in target.iter_mut().enumerate() {
                let f0 = lo * (hi / lo).powf(b as f32 / BANDS as f32);
                let f1 = lo * (hi / lo).powf((b + 1) as f32 / BANDS as f32);
                let (i0, i1) = ((f0 / bin_hz) as usize, ((f1 / bin_hz) as usize).max((f0 / bin_hz) as usize + 1));
                let mut m = 0.0f32;
                for i in i0..i1.min(N / 2) {
                    m = m.max((re[i] * re[i] + im[i] * im[i]).sqrt());
                }
                // to dB, with a gentle tilt so the treble isn't always flat
                let db = 20.0 * (m / (N as f32 * 0.25) + 1e-6).log10() + (b as f32 / BANDS as f32) * 12.0;
                *t = ((db + 62.0) / 58.0).clamp(0.0, 1.0);
                if f1 < 160.0 {
                    bass += *t;
                }
            }
            self.wave = take[take.len().saturating_sub(1024)..].to_vec();
        } else {
            self.wave.clear();
        }
        for b in 0..BANDS {
            let k = if target[b] > self.bands[b] { 0.55 } else { 0.12 };
            self.bands[b] += (target[b] - self.bands[b]) * k;
            if self.bands[b] >= self.peaks[b] {
                self.peaks[b] = self.bands[b];
                self.peak_hold[b] = 0.5;
            } else if self.peak_hold[b] > 0.0 {
                self.peak_hold[b] -= dt;
            } else {
                self.peaks[b] = (self.peaks[b] - dt * 0.6).max(0.0);
            }
        }
        self.energy = self.bands.iter().sum::<f32>() / BANDS as f32;
        self.bass_avg = self.bass_avg * 0.95 + bass * 0.05;
        if playing && bass > self.bass_avg * 1.25 && bass > 0.8 && self.beat < 0.3 {
            self.beat = 1.0;
            self.burst();
        }
        self.beat = (self.beat - dt * 3.0).max(0.0);
        self.spin += dt * (0.4 + self.energy * 2.0) * if playing { 1.0 } else { 0.0 };
        self.hist_t += dt;
        if self.hist_t >= 1.0 / 20.0 {
            self.hist_t = 0.0;
            self.history.insert(0, self.bands);
            self.history.truncate(HISTORY);
        }
        for s in &mut self.sparks {
            s.x += s.vx * dt;
            s.y += s.vy * dt;
            s.vx *= 0.985;
            s.vy *= 0.985;
            s.life -= dt;
        }
        self.sparks.retain(|s| s.life > 0.0);
        if self.mode == Mode::Phosphor {
            self.trace();
        }
    }

    fn burst(&mut self) {
        for _ in 0..24 {
            let a = self.rand() * std::f32::consts::TAU;
            let v = 80.0 + self.rand() * 220.0;
            let c = hue(self.rand());
            let life = 0.8 + self.rand() * 0.8;
            self.sparks.push(Spark { x: 320.0 + a.cos() * 90.0, y: 240.0 + a.sin() * 90.0, vx: a.cos() * v, vy: a.sin() * v, life, c });
        }
    }

    /// Full-screen draw. `a` fades the whole thing in.
    pub fn draw(&self, pix: &mut Pixmap, a: f32) {
        gfx::darken(pix, 1.0 - 0.9 * a);
        match self.mode {
            Mode::Spectrum => self.spectrum(pix, a),
            Mode::Phosphor => self.phosphor(pix, a),
            Mode::Halo => self.halo(pix, a, 320.0, 232.0, 1.0, self.art.as_ref()),
            Mode::Horizon => self.horizon(pix, a),
        }
    }

    fn spectrum(&self, pix: &mut Pixmap, a: f32) {
        // VFD-style segmented columns with peak caps and a dim reflection
        let (x0, base, w, rows) = (40.0, 330.0, 560.0, 26);
        let col = w / BANDS as f32;
        for b in 0..BANDS {
            let x = x0 + b as f32 * col;
            let lit = (self.bands[b] * rows as f32) as usize;
            let c = hue(b as f32 / (BANDS - 1) as f32);
            for r in 0..rows {
                let y = base - r as f32 * 9.0;
                let on = r < lit;
                gfx::fill_rect(pix, x + 1.0, y - 6.0, col - 3.0, 6.0, if on { c.alpha(a) } else { c.alpha(0.06 * a) });
                if on {
                    // reflection
                    let ry = base + 12.0 + r as f32 * 5.0;
                    if ry < 470.0 {
                        gfx::fill_rect(pix, x + 1.0, ry, col - 3.0, 3.0, c.alpha(a * 0.18 * (1.0 - r as f32 / rows as f32)));
                    }
                }
            }
            let py = base - (self.peaks[b] * rows as f32).floor() * 9.0;
            gfx::fill_rect(pix, x + 1.0, py - 6.0, col - 3.0, 2.0, Rgba::WHITE.alpha(0.9 * a));
        }
        // a glow along the floor on beats
        if self.beat > 0.0 {
            gfx::fill_rect(pix, x0, base + 2.0, w, 3.0, VFD.alpha(self.beat * 0.6 * a));
        }
    }

    /// Fades the afterglow and draws the newest trace into it.
    fn trace(&mut self) {
        for px in self.trail.data_mut().chunks_mut(4) {
            for c in px.iter_mut() {
                *c = (*c as f32 * 0.86) as u8;
            }
        }
        let n = self.wave.len();
        if n > 2 {
            let gain = 150.0 / (self.energy * 0.6 + 0.4);
            // XY: mid up the screen, side across (a goniometer). Mono music
            // collapses that to a line, so mix in the signal against a
            // delayed copy of itself, which draws loops instead.
            let (mut ms, mut ss) = (1e-6f32, 0.0f32);
            for f in &self.wave {
                ms += (f[0] + f[1]).powi(2);
                ss += (f[0] - f[1]).powi(2);
            }
            let stereo = (ss / ms).sqrt().clamp(0.0, 1.0) * 3.0;
            let stereo = stereo.min(1.0);
            const LAG: usize = 23;
            let mut pb = tiny_skia::PathBuilder::new();
            for (i, f) in self.wave.iter().enumerate().skip(LAG) {
                let (m, s) = ((f[0] + f[1]) * 0.7071, (f[0] - f[1]) * 0.7071);
                let d = self.wave[i - LAG];
                let lagged = (d[0] + d[1]) * 0.7071;
                let x = s * stereo + lagged * (1.0 - stereo);
                let (x, y) = (320.0 + x * gain, 236.0 - m * gain);
                if i == LAG { pb.move_to(x, y) } else { pb.line_to(x, y) }
            }
            if let Some(p) = pb.finish() {
                gfx::stroke_path(&mut self.trail, &p, VFD.alpha(0.35), 3.0);
                gfx::stroke_path(&mut self.trail, &p, Rgba(200, 255, 245, 255).alpha(0.8), 1.0);
            }
            // and the waveform along the bottom
            let mut pb = tiny_skia::PathBuilder::new();
            for i in 0..n {
                let f = self.wave[i];
                let (x, y) = (40.0 + i as f32 / n as f32 * 560.0, 430.0 - (f[0] + f[1]) * 40.0);
                if i == 0 { pb.move_to(x, y) } else { pb.line_to(x, y) }
            }
            if let Some(p) = pb.finish() {
                gfx::stroke_path(&mut self.trail, &p, KEYS[1].alpha(0.6), 1.2);
            }
        }
    }

    fn phosphor(&self, pix: &mut Pixmap, a: f32) {
        // graticule
        for k in -4..=4 {
            let c = VFD.alpha(0.07 * a);
            gfx::fill_rect(pix, 320.0 + k as f32 * 40.0, 76.0, 1.0, 320.0, c);
            gfx::fill_rect(pix, 160.0, 236.0 + k as f32 * 40.0, 320.0, 1.0, c);
        }
        let paint = PixmapPaint { opacity: a, blend_mode: BlendMode::Plus, quality: FilterQuality::Nearest };
        pix.draw_pixmap(0, 0, self.trail.as_ref(), &paint, Transform::identity(), None);
    }

    /// The disc ringed by the spectrum. Also used, small, beside the CD
    /// player's track list (`scale` < 1).
    pub fn halo(&self, pix: &mut Pixmap, a: f32, cx: f32, cy: f32, scale: f32, label: Option<&Pixmap>) {
        let pulse = 1.0 + self.beat * 0.08;
        let r0 = 78.0 * scale * pulse;
        // two mirrored rings of bars
        for side in [1.0f32, -1.0] {
            for b in 0..BANDS {
                let t = b as f32 / BANDS as f32;
                let ang = -std::f32::consts::FRAC_PI_2 + side * (t * std::f32::consts::PI + 0.03) + self.spin * 0.15;
                let len = 6.0 * scale + self.bands[b] * 90.0 * scale;
                let (c, s) = (ang.cos(), ang.sin());
                let col = hue(t);
                gfx::line(pix, cx + c * r0, cy + s * r0, cx + c * (r0 + len), cy + s * (r0 + len), col.alpha(0.25 * a), 5.0 * scale);
                gfx::line(pix, cx + c * r0, cy + s * r0, cx + c * (r0 + len), cy + s * (r0 + len), col.alpha(a), 2.0 * scale);
            }
        }
        // the disc itself
        let r = r0 - 8.0 * scale;
        if let Some(p) = gfx::circle(cx, cy, r) {
            gfx::fill_path(pix, &p, Rgba(8, 14, 18, 255).alpha(0.8 * a));
            // the album art printed on the disc, turning with it
            if let (Some(art), Some(mut mask)) = (label, tiny_skia::Mask::new(pix.width(), pix.height())) {
                mask.fill_path(&p, tiny_skia::FillRule::Winding, true, tiny_skia::Transform::identity());
                let k = 2.0 * r / art.width().min(art.height()).max(1) as f32;
                let t = tiny_skia::Transform::from_translate(-(art.width() as f32) / 2.0, -(art.height() as f32) / 2.0)
                    .post_scale(k, k)
                    .post_rotate(self.spin.to_degrees() * 0.35)
                    .post_translate(cx, cy);
                let paint = tiny_skia::PixmapPaint { opacity: 0.92 * a, quality: tiny_skia::FilterQuality::Bilinear, ..Default::default() };
                pix.draw_pixmap(0, 0, art.as_ref(), &paint, t, Some(&mask));
            }
            gfx::stroke_path(pix, &p, Rgba::WHITE.alpha(0.8 * a), 2.0 * scale);
        }
        if let Some(p) = gfx::circle(cx, cy, r * 0.24) {
            if label.is_some() {
                gfx::fill_path(pix, &p, Rgba(4, 6, 10, 255).alpha(0.9 * a));
            }
            gfx::stroke_path(pix, &p, Rgba::WHITE.alpha(0.8 * a), 2.0 * scale);
        }
        // rainbow sheen sweeping round, like light on a real CD
        for k in 0..3 {
            let base = self.spin * 2.0 + k as f32 * std::f32::consts::TAU / 3.0;
            let mut pb = tiny_skia::PathBuilder::new();
            for i in 0..=10 {
                let ang = base + i as f32 / 10.0 * 0.7;
                let rr = r * (0.4 + 0.45 * (k as f32 / 3.0));
                let (x, y) = (cx + rr * ang.cos(), cy + rr * ang.sin());
                if i == 0 { pb.move_to(x, y) } else { pb.line_to(x, y) }
            }
            if let Some(p) = pb.finish() {
                gfx::stroke_path(pix, &p, KEYS[k + 1].alpha(0.45 * a), 2.5 * scale);
            }
        }
        if scale >= 1.0 {
            for s in &self.sparks {
                let al = (s.life / 1.2).min(1.0) * a;
                gfx::fill_rect(pix, s.x - 1.5, s.y - 1.5, 3.0, 3.0, s.c.alpha(al));
            }
        }
    }

    fn horizon(&self, pix: &mut Pixmap, a: f32) {
        let hy = 200.0;
        // sky glow and a sun that swells on the beat
        for i in 0..12 {
            let y = hy - 12.0 * i as f32;
            gfx::fill_rect(pix, 0.0, y - 12.0, 640.0, 12.0, KEYS[3].alpha(0.035 * (12 - i) as f32 * a));
        }
        let sr = 46.0 + self.beat * 8.0 + self.energy * 10.0;
        if let Some(p) = gfx::circle(320.0, hy - 18.0, sr) {
            gfx::fill_path(pix, &p, KEYS[1].alpha(0.85 * a));
        }
        for k in 0..5 {
            let y = hy - 18.0 + k as f32 * 8.0 + 4.0;
            gfx::fill_rect(pix, 260.0, y, 120.0, 3.0 + k as f32 * 0.6, Rgba(2, 4, 8, 255).alpha(a));
        }
        gfx::fill_rect(pix, 0.0, hy, 640.0, 280.0, Rgba(2, 4, 8, 255).alpha(a));
        // grid floor
        for k in -10..=10 {
            let xb = 320.0 + k as f32 * 70.0;
            gfx::line(pix, 320.0 + k as f32 * 6.0, hy, xb * 1.0 + (xb - 320.0) * 1.5, 480.0, KEYS[3].alpha(0.18 * a), 1.0);
        }
        let scroll = (self.time * 0.8).fract();
        for k in 0..10 {
            let z = (k as f32 + 1.0 - scroll) / 10.0;
            let y = hy + 280.0 * z * z;
            gfx::fill_rect(pix, 0.0, y, 640.0, 1.0, KEYS[3].alpha(0.18 * a * z));
        }
        // the spectrum's history as ridges, newest in front
        for (i, row) in self.history.iter().enumerate().rev() {
            let z = 1.0 - i as f32 / HISTORY as f32; // 1 front, ~0 far
            let y0 = hy + 10.0 + 230.0 * z * z;
            let half = 60.0 + 260.0 * z;
            let amp = 20.0 + 85.0 * z;
            let mut pb = tiny_skia::PathBuilder::new();
            pb.move_to(320.0 - half, y0);
            // treble at both edges, bass meeting in the middle
            for b in (0..BANDS).rev() {
                let t = b as f32 / (BANDS - 1) as f32;
                pb.line_to(320.0 - t * half, y0 - row[b] * amp);
            }
            for b in 0..BANDS {
                let t = b as f32 / (BANDS - 1) as f32;
                pb.line_to(320.0 + t * half, y0 - row[b] * amp);
            }
            pb.line_to(320.0 + half, y0);
            let fillp = pb.clone().finish();
            if let Some(p) = fillp {
                gfx::fill_path(pix, &p, Rgba(2, 4, 8, 255).alpha(a));
                gfx::stroke_path(pix, &p, hue(1.0 - z).alpha(a * (0.25 + 0.75 * z)), 1.0 + z);
            }
        }
    }
}
