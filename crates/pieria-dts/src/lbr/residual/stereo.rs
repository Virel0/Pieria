//! Grid 1's stereo part for the first channel pair (table 9-23's partial stereo grid), as
//! `docs/observations/dts-lbr.md` records of ffmpeg's decoder: a gain for each channel, each
//! group of 4 subbands from subband 2 on and each 32 samples, which scales that channel's
//! residual samples.

use pieria_core::Error;

use super::super::bits::Clamped;
use super::tables::ST_GRID;
use super::{CHANNELS, SAMPLES};

/// The groups of subbands: group g holds subbands 2 + 4g to 5 + 4g.
pub(super) const GROUPS: usize = 8;
/// The gains of a group in a frame, one for each 32 samples, each reached at its span's end.
const POINTS: usize = 4;
const SPAN: usize = SAMPLES / POINTS;

/// A gain in quarter steps (2^(q/4)) for each index, a code plus its channel's `nMin`, as
/// measured; past them ffmpeg's decoder gives gains that weren't measured.
const STEPS: [i8; 34] = [
    0, 0, 1, -1, 3, -3, 5, -5, 7, -7, 9, -9, 11, -11, 13, -13, 15, -15, 17, -17, 19, -19, 23, -23,
    27, -27, 31, -31, 35, -35, 39, -39, 39, -43,
];

/// A frame's stereo part as read.
#[derive(Debug, Clone, Copy)]
pub(super) struct StereoGrid {
    /// Each group's gain for each channel at each point, `None` past [`STEPS`].
    points: [[[Option<f32>; POINTS]; CHANNELS]; GROUPS],
    /// Whether all its codes lie within the chunk: only then does the frame take its gains.
    pub(super) applies: bool,
}

impl StereoGrid {
    /// Reads the stereo part where `r` stands, after the grid 3 averages: each channel's `nMin`
    /// of 4 bits, then a code for each group, channel and point, in that order, the reading
    /// going on past the chunk's end as [`Clamped`] reads.
    pub(super) fn read(r: &mut Clamped<'_>) -> Result<Self, Error> {
        let offsets = [r.bits(4), r.bits(4)];
        let mut points = [[[None; POINTS]; CHANNELS]; GROUPS];
        for group in &mut points {
            for (channel, offset) in group.iter_mut().zip(offsets) {
                for point in channel.iter_mut() {
                    let index = r.code(&ST_GRID)? + offset;
                    *point = usize::try_from(index)
                        .ok()
                        .and_then(|i| STEPS.get(i))
                        .map(|&q| 2f64.powf(f64::from(q) / 4.0) as f32);
                }
            }
        }
        Ok(Self {
            points,
            applies: !r.overran(),
        })
    }
}

/// The stereo gains' state from frame to frame: each group's last gain for each channel.
#[derive(Debug, Clone, Copy)]
pub(super) struct Stereo {
    last: [[f32; CHANNELS]; GROUPS],
}

impl Stereo {
    /// Unity gains.
    pub(super) fn new() -> Self {
        Self {
            last: [[1.0; CHANNELS]; GROUPS],
        }
    }

    /// The gains of each sample of each group in channel `channel` for a frame with `grid`
    /// (`None` where the frame has no grid 1 chunk, or its stereo part wasn't read), from the
    /// frame before's last gain to each point's in turn, linearly; unity where the part doesn't
    /// apply. Whether every gain is known.
    pub(super) fn gains(
        &self,
        grid: Option<&StereoGrid>,
        channel: usize,
        out: &mut [[f32; SAMPLES]; GROUPS],
    ) -> bool {
        *out = [[1.0; SAMPLES]; GROUPS];
        let Some(grid) = grid.filter(|g| g.applies) else {
            return true;
        };
        let mut known = true;
        for (group, (row, last)) in out.iter_mut().zip(&self.last).enumerate() {
            let mut from = last.get(channel).copied().unwrap_or(1.0);
            let points = grid.points.get(group).and_then(|g| g.get(channel));
            for (span, to) in row.chunks_mut(SPAN).zip(points.into_iter().flatten()) {
                known &= to.is_some();
                let to = to.unwrap_or(1.0);
                for (k, g) in span.iter_mut().enumerate() {
                    *g = from + (to - from) * k as f32 / SPAN as f32;
                }
                from = to;
            }
        }
        known
    }

    /// Takes the frame's grid as the next frame's start: its last points where it was read,
    /// whether it applied or not, else unity.
    pub(super) fn next(&mut self, grid: Option<&StereoGrid>) {
        for (group, last) in self.last.iter_mut().enumerate() {
            for (channel, l) in last.iter_mut().enumerate() {
                let point = grid
                    .and_then(|g| g.points.get(group))
                    .and_then(|g| g.get(channel))
                    .and_then(|p| p.last().copied().flatten());
                *l = point.unwrap_or(1.0);
            }
        }
    }
}

#[cfg(test)]
mod tests;
