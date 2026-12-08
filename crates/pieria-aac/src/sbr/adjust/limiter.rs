//! SBR's limiter bands, as `docs/observations/aac-sbr-adjust.md` measured them.

use super::super::{Bands, MAX_EDGES, Patches};
use crate::tables::SBR_LIMITER_OCTAVES;

/// The limiter's bands: edges taken from the low-resolution bands and the copies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limiter {
    edges: [u8; MAX_EDGES],
    len: usize,
}

impl Limiter {
    /// The limiter bands for `limiter_bands` 0 to 3. From the low-resolution edges and each
    /// copy's first subband, walking up, of two edges closer than the setting's octaves the
    /// upper goes unless it starts a copy or ends the last, else the lower unless it does.
    /// The range's end can go: ffmpeg then leaves the subbands above the last edge empty.
    pub fn new(bands: &Bands, patches: &Patches, limiter_bands: u8) -> Self {
        let low = bands.low();
        let mut out = Self {
            edges: [0; MAX_EDGES],
            len: 0,
        };
        let (Some(&first), Some(&end)) = (low.first(), low.last()) else {
            return out;
        };
        let Some(&octaves) = usize::from(limiter_bands)
            .checked_sub(1)
            .and_then(|i| SBR_LIMITER_OCTAVES.get(i))
        else {
            let [a, b, ..] = &mut out.edges;
            (*a, *b) = (first, end);
            out.len = 2;
            return out;
        };
        let mut present = [false; MAX_EDGES];
        let mut kept = [false; MAX_EDGES];
        let mark = |set: &mut [bool; MAX_EDGES], e: u8| {
            if let Some(v) = set.get_mut(usize::from(e)) {
                *v = true;
            }
        };
        for &e in low {
            mark(&mut present, e);
        }
        for p in patches.as_slice() {
            mark(&mut present, p.start);
            mark(&mut kept, p.start);
        }
        if let Some(p) = patches.as_slice().last() {
            mark(&mut kept, p.end);
        }
        for (e, _) in present.iter().enumerate().filter(|&(_, &p)| p) {
            if let Some(slot) = out.edges.get_mut(out.len) {
                *slot = e as u8;
                out.len += 1;
            }
        }
        let is_kept = |e: u8| kept.get(usize::from(e)).copied().unwrap_or(false);
        let mut k = 1;
        while k < out.len {
            let pair = out.edges.get(k - 1..=k).unwrap_or_default();
            let &[lo, hi] = pair else { break };
            if (f32::from(hi) / f32::from(lo)).log2() < octaves {
                if !is_kept(hi) {
                    out.remove(k);
                    continue;
                }
                if !is_kept(lo) {
                    // The walk goes on from the kept edge's next neighbour, as ffmpeg's does.
                    out.remove(k - 1);
                    continue;
                }
            }
            k += 1;
        }
        out
    }

    fn remove(&mut self, i: usize) {
        if i < self.len {
            self.edges.copy_within(i + 1..self.len, i);
            self.len -= 1;
        }
    }

    /// The edges, lowest first.
    pub fn edges(&self) -> &[u8] {
        self.edges.get(..self.len).unwrap_or_default()
    }
}
