//! Lumen Prix's sound: "Harbour Lights", a synthwave loop rendered here
//! and streamed from the disc as IMA ADPCM, plus the engine loop and the
//! effects (16-bit PCM, loaded at boot).

use std::f32::consts::TAU;
use std::path::Path;

pub const RATE: u32 = 22_050;
/// The music streams in chunks of this many ADPCM blocks (65,536 samples).
pub const CHUNK_BLOCKS: usize = 1024;
pub const CHUNKS: usize = 16;
const SAMPLES: usize = CHUNKS * CHUNK_BLOCKS * 64;
const BARS: usize = 24;

struct Rng(u32);
impl Rng {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 as f32 / u32::MAX as f32 * 2.0 - 1.0
    }
}

fn hz(midi: f32) -> f32 {
    440.0 * 2f32.powf((midi - 69.0) / 12.0)
}

/// Band-limited-ish saw (a few harmonics' worth of softening).
fn saw(ph: f32) -> f32 {
    let x = ph.fract();
    2.0 * x - 1.0
}

fn square(ph: f32, pw: f32) -> f32 {
    if ph.fract() < pw {
        1.0
    } else {
        -1.0
    }
}

/// One-pole low-pass.
struct Lp(f32);
impl Lp {
    fn run(&mut self, x: f32, cut: f32) -> f32 {
        let a = 1.0 - (-TAU * cut / RATE as f32).exp();
        self.0 += (x - self.0) * a;
        self.0
    }
}

// Am - F - C - G: bass root, chord tones
const CHORDS: [(f32, [f32; 3]); 4] = [(45.0, [57.0, 60.0, 64.0]), (41.0, [53.0, 57.0, 60.0]), (48.0, [55.0, 60.0, 64.0]), (43.0, [55.0, 59.0, 62.0])];
// lead, one note per 8th over 4 bars (0 = rest)
const LEAD: [f32; 32] = [
    76.0, 0.0, 76.0, 79.0, 81.0, 0.0, 79.0, 76.0, //
    77.0, 0.0, 77.0, 76.0, 72.0, 0.0, 0.0, 0.0, //
    79.0, 0.0, 79.0, 81.0, 79.0, 0.0, 76.0, 72.0, //
    74.0, 0.0, 74.0, 76.0, 79.0, 0.0, 74.0, 0.0,
];

pub fn render_music() -> Vec<i16> {
    let sr = RATE as f32;
    let bar = SAMPLES as f32 / BARS as f32 / sr; // seconds
    let beat = bar / 4.0;
    let six = beat / 4.0;
    let mut out = vec![0f32; SAMPLES];
    let mut rng = Rng(0x1234_5678);
    let (mut bass_lp, mut pad_lp, mut hat_hp, mut arp_lp, mut lead_lp) = (Lp(0.0), Lp(0.0), Lp(0.0), Lp(0.0), Lp(0.0));
    let mut ph_bass = 0.0f32;
    let mut ph_pad = [0.0f32; 9];
    let mut ph_arp = 0.0f32;
    let mut ph_lead = [0.0f32; 2];
    let mut lead_f = hz(76.0);
    for (i, o) in out.iter_mut().enumerate() {
        let t = i as f32 / sr;
        let b = ((t / bar) as usize).min(BARS - 1);
        let in_bar = t - b as f32 * bar;
        let (root, tones) = CHORDS[b % 4];
        let section = b / 8;
        let in_beat = in_bar % beat;
        let in_six = in_bar % six;
        let six_i = (in_bar / six) as usize;

        // kick on every beat, the sidechain everything ducks under
        let kt = in_beat;
        let kf = 45.0 + 90.0 * (-kt * 28.0).exp();
        let kick = (TAU * kf * kt).sin() * (-kt * 7.0).exp() * 0.9;
        let duck = 1.0 - 0.6 * (-kt * 9.0).exp();

        // snare on 2 and 4
        let beat_i = (in_bar / beat) as usize;
        let n = rng.next();
        let snare = if beat_i % 2 == 1 { (n * 0.6 + (TAU * 190.0 * kt).sin() * 0.4) * (-kt * 16.0).exp() * 0.55 } else { 0.0 };
        // hats on the off 8ths, plus 16ths in the last section
        let hat_on = six_i % 2 == 1 || (section == 2 && six_i % 4 == 3);
        let hn = n - hat_hp.run(n, 6000.0);
        let hat = if hat_on { hn * (-in_six * 60.0).exp() * 0.28 } else { 0.0 };

        // bass: pumping 8ths, octave on the off-beat
        let eighth = in_bar % (beat / 2.0);
        let oct = if (in_bar / (beat / 2.0)) as usize % 2 == 1 { 12.0 } else { 0.0 };
        ph_bass += hz(root + oct) / sr;
        let benv = (-eighth * 9.0).exp() * 0.8 + 0.2;
        let bass = bass_lp.run(saw(ph_bass), 380.0 + 900.0 * (-eighth * 14.0).exp()) * benv * 0.6;

        // pad: three detuned saws per chord tone
        let mut pad = 0.0;
        for (k, note) in tones.iter().enumerate() {
            for (d, det) in [-0.08f32, 0.0, 0.08].iter().enumerate() {
                let p = &mut ph_pad[k * 3 + d];
                *p += hz(note + det) / sr;
                pad += saw(*p);
            }
        }
        let swell = (in_bar / 0.25).min(1.0);
        let pad = pad_lp.run(pad / 9.0, 1400.0 + 600.0 * (t * 0.4).sin()) * 0.5 * swell * duck;

        // arpeggio from the second section
        let arp = if section >= 1 {
            let seq = [0, 1, 2, 1, 2, 0, 2, 1];
            let note = tones[seq[six_i % 8]] + 12.0;
            ph_arp += hz(note) / sr;
            arp_lp.run(square(ph_arp, 0.3), 2600.0) * (-in_six * 14.0).exp() * 0.22
        } else {
            0.0
        };

        // lead in the last section
        let lead = if section == 2 {
            let k = ((b % 4) * 8 + (in_bar / (beat / 2.0)) as usize) % 32;
            let note = LEAD[k];
            let e8 = in_bar % (beat / 2.0);
            if note > 0.0 {
                lead_f += (hz(note) - lead_f) * 0.004;
                let vib = 1.0 + 0.006 * (TAU * 5.5 * t).sin() * (e8 * 6.0).min(1.0);
                ph_lead[0] += lead_f * vib / sr;
                ph_lead[1] += lead_f * 1.004 * vib / sr;
                let s = saw(ph_lead[0]) + square(ph_lead[1], 0.5) * 0.6;
                lead_lp.run(s, 3000.0) * (1.0 - (-e8 * 60.0).exp()) * (0.55 + 0.45 * (-e8 * 4.0).exp()) * 0.2
            } else {
                lead_lp.run(0.0, 3000.0)
            }
        } else {
            0.0
        };

        *o = kick + snare + hat + bass * duck + pad + arp * duck + lead;
    }
    // echo on the whole mix (3/16 note), wrapping so the loop is seamless
    let d = (six * 3.0 * sr) as usize;
    let dry = out.clone();
    let mut wet = vec![0f32; SAMPLES];
    for _ in 0..2 {
        for i in 0..SAMPLES {
            let j = (i + SAMPLES - d) % SAMPLES;
            wet[i] = dry[j] * 0.22 + wet[j] * 0.35;
        }
    }
    let mix: Vec<f32> = dry.iter().zip(&wet).map(|(a, b)| a + b).collect();
    normalize(&mix, 0.85)
}

fn normalize(x: &[f32], peak: f32) -> Vec<i16> {
    let m = x.iter().fold(1e-6f32, |m, v| m.max(v.abs()));
    x.iter().map(|v| (v / m * peak * 32767.0).round() as i16).collect()
}

/// The engine loop: a buzzy hover-turbine with an exactly periodic tone so
/// it loops cleanly. Played pitched with speed.
fn engine() -> Vec<i16> {
    let sr = RATE as f32;
    let n = RATE as usize / 2;
    let mut rng = Rng(99);
    let mut lp = Lp(0.0);
    let mut noise = vec![0f32; n];
    for v in noise.iter_mut() {
        *v = lp.run(rng.next(), 900.0);
    }
    // cross-fade the noise into its own start
    let fade = 2000;
    for i in 0..fade {
        let a = i as f32 / fade as f32;
        noise[n - fade + i] = noise[n - fade + i] * (1.0 - a) + noise[i] * a;
    }
    let x: Vec<f32> = (0..n)
        .map(|i| {
            let t = i as f32 / sr;
            let f = 110.0; // 55 whole cycles in the loop
            let tone = (TAU * f * t).sin() * 0.5 + saw(f * t) * 0.35 + (TAU * f * 2.0 * t).sin() * 0.25 + (TAU * f * 3.0 * t).sin() * 0.12;
            let whine = (TAU * f * 8.0 * t).sin() * 0.08;
            tone + whine + noise[i] * 0.9
        })
        .collect();
    normalize(&x, 0.8)
}

fn sfx(len: f32, mut f: impl FnMut(f32, f32, &mut Rng) -> f32) -> Vec<i16> {
    let n = (len * RATE as f32) as usize;
    let mut rng = Rng(7);
    let x: Vec<f32> = (0..n).map(|i| f(i as f32 / RATE as f32, len, &mut rng)).collect();
    normalize(&x, 0.8)
}

fn pcm(s: &[i16]) -> Vec<u8> {
    s.iter().flat_map(|v| v.to_le_bytes()).collect()
}

pub fn build(out: &Path) {
    std::fs::create_dir_all(out.join("SND")).unwrap();
    let music = render_music();
    let adpcm = lumen::adpcm::encode(&music);
    assert_eq!(adpcm.len(), CHUNKS * CHUNK_BLOCKS * lumen::snd::ADPCM_BLOCK_BYTES);
    std::fs::write(out.join("SND/HARBOUR.ADP"), &adpcm).unwrap();
    println!("music: {:.1} s, {} KB ADPCM", music.len() as f32 / RATE as f32, adpcm.len() / 1024);
    // a WAV next to the disc for listening
    write_wav(&out.join("../preview/harbour.wav"), &lumen::adpcm::decode(&adpcm));

    crate::write_lz(out, "SND/ENGINE.LZ", &pcm(&engine()));
    let mut lp = Lp(0.0);
    let boost = sfx(0.9, |t, len, r| {
        let sweep = (TAU * (300.0 * t + 900.0 * t * t)).sin() * 0.4;
        let n = lp.run(r.next(), 800.0 + 5000.0 * t / len);
        (sweep + n * 1.6) * (t * 30.0).min(1.0) * (1.0 - t / len).powf(1.5)
    });
    let mut lp2 = Lp(0.0);
    let scrape = sfx(0.5, |t, _, r| {
        let n = r.next();
        let hp = n - lp2.run(n, 2500.0);
        hp * (0.7 + 0.3 * (TAU * 37.0 * t).sin()) + (TAU * 2900.0 * t).sin() * 0.15
    });
    let beep = sfx(0.18, |t, len, _| (TAU * 880.0 * t).sin() * (1.0 - t / len) * (t * 400.0).min(1.0));
    let go = sfx(0.7, |t, len, _| ((TAU * 1760.0 * t).sin() + (TAU * 880.0 * t).sin() * 0.5) * (1.0 - t / len).powf(1.3) * (t * 400.0).min(1.0));
    let chime = sfx(1.2, |t, _, _| {
        let n1 = (TAU * hz(88.0) * t).sin() * (-t * 3.0).exp();
        let t2 = (t - 0.12).max(0.0);
        let n2 = (TAU * hz(95.0) * t2).sin() * (-t2 * 2.5).exp() * if t > 0.12 { 1.0 } else { 0.0 };
        n1 + n2 + (TAU * hz(100.0) * t2).sin() * (-t2 * 5.0).exp() * 0.3
    });
    let blip = sfx(0.08, |t, len, _| square(1200.0 * t + 800.0 * t * t, 0.5) * 0.3 * (1.0 - t / len));
    for (name, s) in [("BOOST", boost), ("SCRAPE", scrape), ("BEEP", beep), ("GO", go), ("CHIME", chime), ("BLIP", blip)] {
        crate::write_lz(out, &format!("SND/{}.LZ", name), &pcm(&s));
    }
}

pub fn write_wav_pub(path: &Path, s: &[i16]) {
    write_wav(path, s)
}

fn write_wav(path: &Path, s: &[i16]) {
    let _ = std::fs::create_dir_all(path.parent().unwrap());
    let mut w = Vec::new();
    let data = (s.len() * 2) as u32;
    w.extend_from_slice(b"RIFF");
    w.extend_from_slice(&(36 + data).to_le_bytes());
    w.extend_from_slice(b"WAVEfmt ");
    w.extend_from_slice(&16u32.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes());
    w.extend_from_slice(&RATE.to_le_bytes());
    w.extend_from_slice(&(RATE * 2).to_le_bytes());
    w.extend_from_slice(&2u16.to_le_bytes());
    w.extend_from_slice(&16u16.to_le_bytes());
    w.extend_from_slice(b"data");
    w.extend_from_slice(&data.to_le_bytes());
    w.extend_from_slice(&pcm(s));
    let _ = std::fs::write(path, w);
}
