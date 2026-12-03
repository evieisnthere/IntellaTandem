"""Synthesise the Tandem power-on sound: a rising swell into a big synth chord.

    python3 boot_chord.py [OUT.wav]      (needs numpy)

Timeline (seconds), which the boot sequence is synchronised to:
    0.00  silence
    0.05  swell: filtered noise rises and sweeps left to right
    0.75  chord hits: D major 9, spread over four octaves, detuned saws with
          a low-pass filter that blooms open, sub-bass underneath
    0.75  logo starts to fade in (fully visible at 1.75)
    3.00  chord releases into a long reverb tail
    6.00  end

Output: 48 kHz, 16-bit stereo WAV.
"""

import sys
import wave

import numpy as np

SR = 48000
DUR = 6.0
HIT = 0.75
N = int(SR * DUR)
t = np.arange(N) / SR
rng = np.random.default_rng(2003)


def note(name):
    names = {"C": 0, "C#": 1, "D": 2, "D#": 3, "E": 4, "F": 5, "F#": 6,
             "G": 7, "G#": 8, "A": 9, "A#": 10, "B": 11}
    pitch, octave = name[:-1], int(name[-1])
    midi = 12 * (octave + 1) + names[pitch]
    return 440.0 * 2 ** ((midi - 69) / 12)


def polyblep_saw(freq, phase0=0.0):
    """Band-limited sawtooth (PolyBLEP), freq may be an array."""
    dt = np.broadcast_to(np.asarray(freq, dtype=np.float64) / SR, (N,))
    phase = (phase0 + np.cumsum(dt)) % 1.0
    y = 2.0 * phase - 1.0
    a = phase < dt
    x = phase[a] / dt[a]
    y[a] -= x + x - x * x - 1.0
    b = phase > 1.0 - dt
    x = (phase[b] - 1.0) / dt[b]
    y[b] -= x * x + x + x + 1.0
    return y


def env_adsr(start, attack, decay, sustain, release_at, release):
    e = np.zeros(N)
    s = t - start
    on = s >= 0
    e[on] = np.minimum(s[on] / attack, 1.0)
    d = s > attack
    e[d] = 1.0 - (1.0 - sustain) * (1.0 - np.exp(-(s[d] - attack) / decay))
    r = t > release_at
    e[r] *= np.exp(-(t[r] - release_at) / release)
    return e


def svf_lowpass(x, cutoff, q=0.9):
    """Chamberlin state-variable low-pass with a per-sample cutoff."""
    f = 2.0 * np.sin(np.pi * np.clip(cutoff, 20, SR / 6) / SR)
    damp = 1.0 / q
    low = band = 0.0
    out = np.empty_like(x)
    for i in range(len(x)):
        low += f[i] * band
        high = x[i] - low - damp * band
        band += f[i] * high
        out[i] = low
    return out


def svf_bandpass(x, cutoff, q=2.0):
    f = 2.0 * np.sin(np.pi * np.clip(cutoff, 20, SR / 6) / SR)
    damp = 1.0 / q
    low = band = 0.0
    out = np.empty_like(x)
    for i in range(len(x)):
        low += f[i] * band
        high = x[i] - low - damp * band
        band += f[i] * high
        out[i] = band
    return out


# ---- Swell: noise through a rising band-pass, panned left to right ----------
swell_t = np.clip((t - 0.05) / (HIT - 0.05), 0, 1)
noise = rng.standard_normal(N)
sweep = 250 * (7000 / 250) ** (swell_t ** 1.6)
swell = svf_bandpass(noise, sweep, q=1.6)
swell_env = np.where(t < HIT, swell_t ** 2.2, np.exp(-(t - HIT) / 0.35))
swell *= swell_env * 0.38
pan = np.clip(swell_t, 0, 1)
swell_l = swell * np.cos(pan * np.pi / 2)
swell_r = swell * np.sin(pan * np.pi / 2)

# ---- Chord: D major 9, detuned saw stacks --------------------------------
VOICING = ["D2", "A2", "E3", "F#3", "A3", "C#4", "E4", "A4", "D5"]
DETUNE_CENTS = [-14, -8, -3, 0, 3, 8, 14]
chord_l = np.zeros(N)
chord_r = np.zeros(N)
for k, name in enumerate(VOICING):
    f0 = note(name)
    for j, cents in enumerate(DETUNE_CENTS):
        f = f0 * 2 ** (cents / 1200)
        # gentle pitch settle into the hit: starts a touch flat
        glide = 1.0 - 0.012 * np.exp(-np.clip(t - HIT, 0, None) / 0.08)
        osc = polyblep_saw(f * glide, phase0=rng.random())
        spread = (j / (len(DETUNE_CENTS) - 1)) * 2 - 1      # -1 .. 1
        p = 0.5 + 0.42 * spread
        gain = 1.0 / (1.0 + 0.25 * k)                         # tame the top
        chord_l += osc * np.cos(p * np.pi / 2) * gain
        chord_r += osc * np.sin(p * np.pi / 2) * gain

amp = env_adsr(HIT, 0.06, 0.9, 0.62, 3.0, 1.1)
# filter blooms open on the hit, then settles
s = np.clip(t - HIT, 0, None)
cutoff = np.where(t < HIT, 200.0,
                  2600 + 6400 * np.exp(-s / 0.45) * (1 - np.exp(-s / 0.05)))
cutoff = cutoff * (0.35 + 0.65 * np.exp(-np.clip(t - 3.0, 0, None) / 1.4))
chord_l = svf_lowpass(chord_l * amp, cutoff)
chord_r = svf_lowpass(chord_r * amp, cutoff)

# ---- Sub-bass and shimmer -----------------------------------------------
sub = (np.sin(2 * np.pi * note("D1") * t) * 0.9
       + np.sin(2 * np.pi * note("D2") * t) * 0.35) * env_adsr(HIT, 0.03, 1.2, 0.5, 2.8, 1.0)
shimmer = (np.sin(2 * np.pi * note("A5") * t) + 0.6 * np.sin(2 * np.pi * note("E6") * t)
           + 0.4 * np.sin(2 * np.pi * note("C#7") * t))
shimmer *= env_adsr(HIT + 0.15, 0.9, 2.0, 0.6, 3.2, 1.5) * 0.06
trem = 0.5 + 0.5 * np.sin(2 * np.pi * 0.35 * t)

dry_l = chord_l * 0.16 + sub * 0.5 + swell_l + shimmer * (0.6 + 0.4 * trem)
dry_r = chord_r * 0.16 + sub * 0.5 + swell_r + shimmer * (1.0 - 0.4 * trem)


# ---- Reverb: convolution with a synthetic decaying-noise hall -----------
def hall_ir(seconds=3.6, seed=0):
    n = int(SR * seconds)
    r = np.random.default_rng(seed)
    tt = np.arange(n) / SR
    ir = r.standard_normal(n) * np.exp(-tt / (seconds / 6.9) * 1.0)
    # darken the tail: one-pole low-pass whose coefficient falls over time
    out = np.empty(n)
    y = 0.0
    a = np.linspace(0.55, 0.92, n)
    for i in range(n):
        y = a[i] * y + (1 - a[i]) * ir[i]
        out[i] = y
    out[: int(SR * 0.012)] = 0.0       # pre-delay
    return out / np.sqrt(np.sum(out ** 2))


def convolve(x, ir):
    m = len(x) + len(ir) - 1
    size = 1 << (m - 1).bit_length()
    y = np.fft.irfft(np.fft.rfft(x, size) * np.fft.rfft(ir, size), size)[: len(x)]
    return y


wet_l = convolve(dry_l, hall_ir(seed=1))
wet_r = convolve(dry_r, hall_ir(seed=2))
mix_l = dry_l * 0.78 + wet_l * 0.55
mix_r = dry_r * 0.78 + wet_r * 0.55

# ---- Master: fade, soft clip, normalise to -1 dBFS ----------------------
fade = np.clip((DUR - t) / 0.4, 0, 1)
stereo = np.stack([mix_l, mix_r], axis=1) * fade[:, None]
stereo /= np.max(np.abs(stereo))
stereo = np.tanh(stereo * 1.4) / np.tanh(1.4)
stereo *= 10 ** (-1 / 20)

out = sys.argv[1] if len(sys.argv) > 1 else "boot_chord.wav"
pcm = (np.clip(stereo, -1, 1) * 32767).astype("<i2")
with wave.open(out, "wb") as w:
    w.setnchannels(2)
    w.setsampwidth(2)
    w.setframerate(SR)
    w.writeframes(pcm.tobytes())
print("wrote", out)
