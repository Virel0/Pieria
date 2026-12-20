//! The tonal part's synthesis: each tone adds its base function to a span of 128-line spectra,
//! one every 128 samples; an inverse MDCT of each, a window and overlap-add give the samples
//! (9.6.2.3.3 and 9.6.4, with what `docs/observations/dts-lbr.md` records of ffmpeg's decoder).

mod coefficients;
mod dct;

use coefficients::{CORRECTION, ENVELOPE, WINDOW};
use dct::{Dct4, LANES};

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
    /// `HELD` spectra for each channel, in a ring: the current frame's first is at
    /// `first[channel]`, the next ones after it, from the ring's start again after its end.
    spectra: Vec<[f32; LINES]>,
    /// Where each channel's current frame's first spectrum is in its ring: 0, `SPECTRA` or
    /// `2 · SPECTRA`.
    first: Vec<usize>,
    /// The second half of the last windowed transform of each channel.
    overlap: Vec<[f32; LINES]>,
    /// The DCT-IV the inverse MDCT reduces to.
    dct: Dct4,
    /// cos(π/128 (m + ½)(k + ½)) for the DCT-IV straight from its definition, column k: the
    /// terms of every output line for input line k side by side.
    #[cfg(test)]
    cosines: Vec<[f32; LINES]>,
    /// sin(2π i/256).
    sines: [f32; 256],
}

impl Synthesis {
    /// Empty spectra for `channels` channels.
    pub(super) fn new(channels: usize) -> Self {
        #[cfg(test)]
        let mut cosines = vec![[0.0; LINES]; LINES];
        #[cfg(test)]
        for (k, column) in cosines.iter_mut().enumerate() {
            for (m, c) in column.iter_mut().enumerate() {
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
            first: vec![0; channels],
            overlap: vec![[0.0; LINES]; channels],
            dct: Dct4::new(),
            #[cfg(test)]
            cosines,
            sines,
        }
    }

    /// Clears the spectra and the overlap, as at the start of a stream.
    pub(super) fn reset(&mut self) {
        for s in self.spectra.iter_mut().chain(self.overlap.iter_mut()) {
            s.fill(0.0);
        }
        self.first.fill(0);
    }

    /// Where channel `channel`'s spectrum `spectrum`, counted from the current frame's first, is
    /// in `spectra`; none from `HELD` on.
    fn slot(&self, channel: usize, spectrum: usize) -> Option<usize> {
        let first = self.first.get(channel)?;
        (spectrum < HELD).then(|| channel * HELD + (first + spectrum) % HELD)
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
        for s in 0..span {
            let envelope = ENVELOPE
                .get(((s + 1) << (4 - g)) - 1)
                .copied()
                .unwrap_or(0.0);
            let slot = self.slot(channel, tone.start + s);
            if let Some(spectrum) = slot.and_then(|slot| self.spectra.get_mut(slot)) {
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

    /// Adds `lines` to channel `channel`'s spectrum `spectrum`, counted from the current frame's
    /// first.
    pub(super) fn add_spectrum(&mut self, channel: usize, spectrum: usize, lines: &[f32; LINES]) {
        let slot = self.slot(channel, spectrum);
        if let Some(s) = slot.and_then(|slot| self.spectra.get_mut(slot)) {
            for (x, v) in s.iter_mut().zip(lines) {
                *x += v;
            }
        }
    }

    /// Transforms channel `channel`'s first `SPECTRA` spectra into `out`'s 4,096 samples and
    /// clears them, to be the last of the next frame's.
    pub(super) fn render(&mut self, channel: usize, out: &mut [f32]) {
        let Some(first) = self.first.get_mut(channel) else {
            return;
        };
        let at = channel * HELD + *first;
        *first = (*first + SPECTRA) % HELD;
        let (Some(spectra), Some(overlap)) = (
            self.spectra.get_mut(at..at + SPECTRA),
            self.overlap.get_mut(channel),
        ) else {
            return;
        };
        let mut z = [[0.0f32; LINES]; LANES];
        let (blocks, _) = out.as_chunks_mut::<LINES>();
        let groups = spectra.as_chunks_mut::<LANES>().0.iter_mut();
        for (spectra, chunks) in groups.zip(blocks.chunks_mut(LANES)) {
            self.dct.run(spectra, &mut z);
            *spectra = [[0.0; LINES]; LANES];
            for (z, chunk) in z.iter().zip(chunks) {
                overlap_add(z, chunk, overlap);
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

/// The DCT-IV of `x` into `z`, straight from its definition: each output line the sum of its
/// products in order of input line, from −0, as `Iterator::sum` adds them. Taking the input
/// lines in the outer loop keeps that order while the 128 sums run side by side, which the
/// compiler vectorizes without changing a bit. The decoder ran it until the FFT of [`Dct4`]
/// took its place; tests hold that one to it.
#[cfg(test)]
fn dct4(cosines: &[[f32; LINES]], x: &[f32; LINES], z: &mut [f32; LINES]) {
    // A block of output lines at a time, so that their sums stay in registers.
    for (b, block) in z.as_chunks_mut::<BLOCK>().0.iter_mut().enumerate() {
        let mut sums = [-0.0f32; BLOCK];
        for (column, v) in cosines.iter().zip(x) {
            let Some(terms) = column.get(b * BLOCK..(b + 1) * BLOCK) else {
                continue;
            };
            for (out, c) in sums.iter_mut().zip(terms) {
                *out += c * v;
            }
        }
        *block = sums;
    }
}

/// The output lines [`dct4`] sums at a time, so that their sums stay in registers: 32 on x86-64,
/// whose 16 vector registers hold 8 sums of 4 lines, which measured 10 % faster there than all
/// 128; all 128 elsewhere, which measured faster on aarch64.
#[cfg(test)]
const BLOCK: usize = if cfg!(target_arch = "x86_64") {
    32
} else {
    LINES
};

/// The inverse MDCT's 256 samples from the DCT-IV's 128 `z`: z[64..] forwards, then z backwards
/// negated, then z[..64] negated; windowed, the first 128 added to `overlap` into `out`, the
/// rest kept in `overlap` for the next.
fn overlap_add(z: &[f32; LINES], out: &mut [f32; LINES], overlap: &mut [f32; LINES]) {
    const HALF: usize = LINES / 2;
    let (z_low, z_high) = z.split_at(HALF);
    let (w_low, w_high) = WINDOW.split_at(HALF);
    let (out_low, out_high) = out.split_at_mut(HALF);
    let (overlap_low, overlap_high) = overlap.split_at_mut(HALF);
    // Samples 0 to 63 take z[64..] forwards and the window's start, 64 to 127 z[64..]
    // backwards, negated.
    for (((o, before), w), y) in out_low.iter_mut().zip(&*overlap_low).zip(w_low).zip(z_high) {
        *o = before + w * y;
    }
    let ys = z_high.iter().rev();
    for (((o, before), w), y) in out_high.iter_mut().zip(&*overlap_high).zip(w_high).zip(ys) {
        *o = before + w * -y;
    }
    // Samples 128 to 191 take z[..64] backwards, negated, 192 to 255 z[..64] forwards, negated,
    // the window falling from its middle.
    let ws = w_high.iter().rev().zip(z_low.iter().rev());
    for (o, (w, y)) in overlap_low.iter_mut().zip(ws) {
        *o = w * -y;
    }
    let ws = w_low.iter().rev().zip(z_low);
    for (o, (w, y)) in overlap_high.iter_mut().zip(ws) {
        *o = w * -y;
    }
}

#[cfg(test)]
mod tests;
