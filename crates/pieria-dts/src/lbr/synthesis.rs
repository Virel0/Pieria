//! The tonal part's synthesis: each tone adds its base function to a span of 128-line spectra,
//! one every 128 samples; an inverse MDCT of each, a window and overlap-add give the samples
//! (9.6.2.3.3 and 9.6.4, with what `docs/observations/dts-lbr.md` records of ffmpeg's decoder).

mod coefficients;

use coefficients::{CORRECTION, ENVELOPE, WINDOW};

/// Lines in a spectrum, and samples each one adds.
pub(super) const LINES: usize = 128;
/// Spectra in a frame of 4,096 samples.
pub(super) const SPECTRA: usize = 32;
/// Spectra held from the current frame's first on: the longest base function, 64 spectra, starts
/// at most 22 into the frame its tone comes in.
const HELD: usize = 96;
/// The highest line a tone may centre on with all 11 of its lines below 128; past it ffmpeg's
/// decoder does what wasn't measured, so such a tone is left out.
const TOP_LINE: u32 = 122;
/// The phase offset of the first spectrum by a tone's line (`ph0_shift` of 9.6.2.3.3), in 256ths
/// of a turn.
const START_SHIFT: [i32; 8] = [-32, 96, -96, 32, 96, -32, 32, -96];

/// A tone to synthesize.
#[derive(Debug, Clone, Copy)]
pub(super) struct Tone {
    /// Its group, 0 for the shortest base functions to 4 for the longest.
    pub(super) group: u32,
    /// Its frequency, in lines over 2^(group + 1).
    pub(super) frequency: u32,
    /// Its phase, in eighths of a turn.
    pub(super) phase: u32,
    /// Its linear amplitude.
    pub(super) amplitude: f32,
    /// The spectrum it starts at, from the current frame's first.
    pub(super) start: usize,
}

/// The spectra and overlap of each output channel, and the transform's tables.
#[derive(Debug, Clone)]
pub(super) struct Synthesis {
    /// `HELD` spectra for each channel.
    spectra: Vec<[f32; LINES]>,
    /// The second half of the last windowed transform of each channel.
    overlap: Vec<[f32; LINES]>,
    /// cos(π/128 (m + ½)(k + ½)) for the DCT-IV the inverse MDCT reduces to, row m.
    cosines: Vec<[f32; LINES]>,
    /// sin(2π i/256).
    sines: [f32; 256],
}

impl Synthesis {
    /// Empty spectra for `channels` channels.
    pub(super) fn new(channels: usize) -> Self {
        let mut cosines = vec![[0.0; LINES]; LINES];
        for (m, row) in cosines.iter_mut().enumerate() {
            for (k, c) in row.iter_mut().enumerate() {
                let x = std::f64::consts::PI / LINES as f64 * (m as f64 + 0.5) * (k as f64 + 0.5);
                *c = x.cos() as f32;
            }
        }
        let mut sines = [0.0; 256];
        for (i, s) in sines.iter_mut().enumerate() {
            *s = (std::f64::consts::TAU * i as f64 / 256.0).sin() as f32;
        }
        Self {
            spectra: vec![[0.0; LINES]; HELD * channels],
            overlap: vec![[0.0; LINES]; channels],
            cosines,
            sines,
        }
    }

    /// Clears the spectra and the overlap, as at the start of a stream.
    pub(super) fn reset(&mut self) {
        for s in self.spectra.iter_mut().chain(self.overlap.iter_mut()) {
            s.fill(0.0);
        }
    }

    /// Adds `tone`'s base function to channel `channel`'s spectra: 4 · 2^group of them, each the
    /// envelope's share of its amplitude spread over 11 lines by the correction coefficients,
    /// its phase turning by the tone's rotation from one to the next.
    pub(super) fn add(&mut self, channel: usize, tone: &Tone) {
        let g = tone.group.min(4);
        let line = tone.frequency >> (g + 1);
        if line > TOP_LINE {
            return;
        }
        let offset = ((tone.frequency & ((2 << g) - 1)) << (4 - g)) as usize;
        let Some(weights) = CORRECTION.get(offset) else {
            return;
        };
        let rotation = (256 - ((offset as i32 + (line as i32 & 1) * 32) * 4)) & 255;
        let shift = START_SHIFT
            .get((line as usize & 3) * 2 + (tone.frequency as usize & 1))
            .copied()
            .unwrap_or(0);
        let mut phase =
            128 - 32 * tone.phase as i32 - ((rotation << (g + 1)) - rotation) + shift + 64;
        let span = 4usize << g;
        let base = channel * HELD + tone.start;
        for s in 0..span {
            let envelope = ENVELOPE
                .get(((s + 1) << (4 - g)) - 1)
                .copied()
                .unwrap_or(0.0);
            if let Some(spectrum) = self
                .spectra
                .get_mut(base + s)
                .filter(|_| tone.start + s < HELD)
            {
                spread(
                    spectrum,
                    &self.sines,
                    line,
                    weights,
                    tone.amplitude * envelope,
                    phase,
                );
            }
            phase += rotation;
        }
    }

    /// Adds `values` to lines `line` to `line + 3` of spectrum `spectrum`, counted from the
    /// current frame's first, on every channel.
    pub(super) fn add_lines(&mut self, spectrum: usize, line: usize, values: &[f32; 4]) {
        if spectrum >= HELD {
            return;
        }
        for channel in 0..self.overlap.len() {
            if let Some(s) = self.spectra.get_mut(channel * HELD + spectrum) {
                for (x, v) in s.iter_mut().skip(line).zip(values) {
                    *x += v;
                }
            }
        }
    }

    /// Transforms channel `channel`'s first `SPECTRA` spectra into `out`'s 4,096 samples, then
    /// moves its later spectra up to the front.
    pub(super) fn render(&mut self, channel: usize, out: &mut [f32]) {
        let base = channel * HELD;
        let mut z = [0.0f32; LINES];
        for (block, chunk) in out
            .as_chunks_mut::<LINES>()
            .0
            .iter_mut()
            .take(SPECTRA)
            .enumerate()
        {
            let Some(spectrum) = self.spectra.get(base + block) else {
                continue;
            };
            dct4(&self.cosines, spectrum, &mut z);
            let Some(overlap) = self.overlap.get_mut(channel) else {
                continue;
            };
            // The inverse MDCT's 256 samples from the DCT-IV's 128: z[64..] forwards, then z
            // backwards negated, then z[..64] negated; windowed and added to the overlap.
            for (n, o) in chunk.iter_mut().enumerate() {
                let y = z
                    .get(n + 64)
                    .copied()
                    .unwrap_or_else(|| -z.get(191 - n).copied().unwrap_or(0.0));
                *o = overlap.get(n).copied().unwrap_or(0.0) + window(n) * y;
            }
            for (n, o) in overlap.iter_mut().enumerate() {
                let m = n + LINES;
                let y = if m < 192 {
                    -z.get(191 - m).copied().unwrap_or(0.0)
                } else {
                    -z.get(m - 192).copied().unwrap_or(0.0)
                };
                *o = window(m) * y;
            }
        }
        if let Some(held) = self.spectra.get_mut(base..base + HELD) {
            held.copy_within(SPECTRA.., 0);
            for s in held.iter_mut().skip(HELD - SPECTRA) {
                s.fill(0.0);
            }
        }
    }
}

/// Adds a tone's 11 lines around `line` to `spectrum`: line `line + j` gets
/// `amplitude · weights[j + 5] · sin(2π(phase + 64 j)/256)`; lines below 0 fold back onto line
/// `−(line + j) − 1` where `line` is above 0, and are left out where it is 0, as ffmpeg's
/// decoder does.
fn spread(
    spectrum: &mut [f32; LINES],
    sines: &[f32; 256],
    line: u32,
    weights: &[f32; 11],
    amplitude: f32,
    phase: i32,
) {
    for (j, &w) in (-5i32..=5).zip(weights) {
        let sine = sines
            .get(((phase + 64 * j) & 255) as usize)
            .copied()
            .unwrap_or(0.0);
        let value = amplitude * w * sine;
        let k = line as i32 + j;
        let target = if k >= 0 {
            k as usize
        } else if line > 0 {
            (-k - 1) as usize
        } else {
            continue;
        };
        if let Some(x) = spectrum.get_mut(target) {
            *x += value;
        }
    }
}

/// The DCT-IV of `x` into `z`, straight from its definition.
fn dct4(cosines: &[[f32; LINES]], x: &[f32; LINES], z: &mut [f32; LINES]) {
    for (out, row) in z.iter_mut().zip(cosines) {
        *out = row.iter().zip(x).map(|(c, v)| c * v).sum();
    }
}

/// The window at sample `n` of 256.
fn window(n: usize) -> f32 {
    let i = if n < LINES { n } else { 2 * LINES - 1 - n };
    WINDOW.get(i).copied().unwrap_or(0.0)
}
