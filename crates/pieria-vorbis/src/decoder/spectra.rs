//! A packet's spectra (Vorbis I, 4.3.2 to 4.3.6): floors in channel order, residues by submap,
//! inverse coupling, then each channel's residue times its floor curve.

use pieria_core::Error;

use super::{Codec, Worker};
use crate::bits::Bits;
use crate::floor::{Decoded, Floor};

impl Worker {
    /// Decodes the spectra of a block of `n` of `codec`'s stream with mapping `mapping` into
    /// `self.spectrum`, `n / 2` values per channel. Gives `false` when the packet ended in the floors, so every channel
    /// is silent; an error when a floor 0 names a book it doesn't have.
    #[inline(always)]
    pub(super) fn spectra(
        &mut self,
        codec: &Codec,
        b: &mut Bits<'_>,
        mapping: usize,
        n: usize,
    ) -> Result<bool, Error> {
        let half = n / 2;
        let Self {
            spectrum,
            floors,
            scratch,
            ..
        } = self;
        let Codec {
            setup,
            channels,
            db,
            ..
        } = codec;
        let channels = *channels;
        let Some(map) = setup.mappings.get(mapping) else {
            return Ok(false);
        };
        let books = &setup.codebooks;
        for (ch, (state, ys, coefficients)) in floors.iter_mut().enumerate().take(channels) {
            let submap = map.mux.get(ch).copied().unwrap_or(0);
            let floor = map.submaps.get(submap).and_then(|s| setup.floors.get(s.0));
            *state = match floor {
                Some(Floor::One(f)) => f.decode(b, books, ys),
                Some(Floor::Zero(f)) => f.decode(b, books, coefficients)?,
                None => Decoded::Ended,
            };
            if *state == Decoded::Ended {
                return Ok(false);
            }
        }
        // A channel coupled with one that has a floor gets its residue too (4.3.3).
        let mut no_residue = [true; 256];
        for (slot, f) in no_residue.iter_mut().zip(floors.iter()) {
            *slot = f.0 != Decoded::Used;
        }
        for &(m, a) in &map.coupling {
            if !no_residue.get(m).copied().unwrap_or(true)
                || !no_residue.get(a).copied().unwrap_or(true)
            {
                for c in [m, a] {
                    if let Some(slot) = no_residue.get_mut(c) {
                        *slot = false;
                    }
                }
            }
        }
        let spectrum = spectrum.get_mut(..channels * half).unwrap_or_default();
        spectrum.fill(0.0);
        for (s, &(_, residue)) in map.submaps.iter().enumerate() {
            let Some(residue) = setup.residues.get(residue) else {
                continue;
            };
            let mut skip = Vec::with_capacity(channels);
            let mut vectors: Vec<&mut [f32]> = Vec::with_capacity(channels);
            for (c, v) in spectrum.chunks_exact_mut(half).enumerate() {
                if map.mux.get(c) == Some(&s) {
                    skip.push(no_residue.get(c).copied().unwrap_or(true));
                    vectors.push(v);
                }
            }
            residue.decode(b, books, &mut vectors, &skip, scratch);
        }
        for &(m, a) in map.coupling.iter().rev() {
            uncouple(spectrum, half, m, a);
        }
        for (ch, v) in spectrum.chunks_exact_mut(half).enumerate() {
            let submap = map.mux.get(ch).copied().unwrap_or(0);
            let floor = map.submaps.get(submap).and_then(|s| setup.floors.get(s.0));
            match (floors.get(ch), floor) {
                (Some((Decoded::Used, ys, _)), Some(Floor::One(f))) => f.apply(ys, v, db),
                (Some((Decoded::Used, _, coefficients)), Some(Floor::Zero(f))) => {
                    f.apply(coefficients, v);
                }
                _ => v.fill(0.0),
            }
        }
        Ok(true)
    }
}

/// Turns coupled channels `m` (magnitude) and `a` (angle) back into two channels (4.3.5).
#[inline(always)]
fn uncouple(spectrum: &mut [f32], half: usize, m: usize, a: usize) {
    let (low, high) = (m.min(a), m.max(a));
    let Some((first, rest)) = spectrum
        .get_mut(low * half..)
        .map(|s| s.split_at_mut(half.min(s.len())))
    else {
        return;
    };
    let Some(second) = rest.get_mut((high - low - 1) * half..(high - low) * half) else {
        return;
    };
    let (mags, angs) = if m < a {
        (first, second)
    } else {
        (second, first)
    };
    for (mag, ang) in mags.iter_mut().zip(angs.iter_mut()) {
        let (m, a) = (*mag, *ang);
        (*mag, *ang) = if m > 0.0 {
            if a > 0.0 { (m, m - a) } else { (m + a, m) }
        } else if a > 0.0 {
            (m, m + a)
        } else {
            (m - a, m)
        };
    }
}
