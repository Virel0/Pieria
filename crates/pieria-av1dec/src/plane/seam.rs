//! A plane cut into bands of lines, each a plane of its own lines alone, so that threads paint
//! a frame's rows of superblocks at once (`docs/decisions/av1-cpu-decoder.md`). A band reads
//! one line outside itself, the last of the band above, for the edges of intra prediction: the
//! band above hands it down, a superblock at a time, in a buffer of its own.

use std::sync::Arc;

use pieria_core::{Error, Limits};

use super::{Plane, Sample};
use crate::shared::{Filled, Rest};

/// The lines a band shares with its neighbours.
#[derive(Debug)]
pub(super) struct Seam<T: Copy> {
    /// The last line of the band above, as far as it was handed down.
    above: Option<Arc<Filled<T>>>,
    /// Where the band's own last line goes, for the band below, and how much of it went.
    below: Option<Rest<T>>,
    handed: usize,
}

impl<T: Copy> Default for Seam<T> {
    fn default() -> Self {
        Self {
            above: None,
            below: None,
            handed: 0,
        }
    }
}

/// A copy of a plane is whole: it shares no line.
impl<T: Copy> Clone for Seam<T> {
    fn clone(&self) -> Self {
        Self::default()
    }
}

/// Planes are the same when their samples are.
impl<T: Copy> PartialEq for Seam<T> {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl<T: Copy> Eq for Seam<T> {}

impl<T: Copy> Seam<T> {
    /// `len` samples from `x` of a line outside the plane: of the one above it if `just_above`
    /// and it has one, as far as that was handed down, and none otherwise.
    #[cold]
    pub(super) fn above(&self, x: usize, just_above: bool, len: usize) -> &[T] {
        let Some(line) = self.above.as_ref().filter(|_| just_above) else {
            return &[];
        };
        let line = line.filled();
        let end = x.saturating_add(len).min(line.len());
        line.get(x..end).unwrap_or_default()
    }
}

impl<T: Sample> Plane<T> {
    /// Cuts the plane, none of whose lines is final, into bands of `lines` lines, the last of
    /// those left: each holds its own lines, at their places in the plane, and reads the line
    /// above them as far as the band above handed it down. The plane itself is left with no
    /// line, to take the bands back in order ([`Plane::join`]). Within `limits`.
    pub(crate) fn bands(&mut self, lines: usize, limits: &Limits) -> Result<Vec<Self>, Error> {
        let mut bands = Vec::new();
        let per = lines.saturating_mul(self.width);
        if per == 0 {
            return Ok(bands);
        }
        let mut rest = self.data.split_off(0);
        let (mut top, mut above) = (self.top, None);
        while !rest.is_empty() {
            let after = rest.split_off(per);
            let below = if after.is_empty() {
                None
            } else {
                let line = vec![T::default(); Self::fits(self.width, 1, limits)?];
                Some(Rest::new(line, None))
            };
            let held = rest.len() / self.width;
            let seam = Seam {
                above: std::mem::replace(&mut above, below.as_ref().map(Rest::shared)),
                below,
                handed: 0,
            };
            bands.push(Self {
                data: std::mem::replace(&mut rest, after),
                width: self.width,
                height: self.height,
                top,
                seam,
            });
            top += held;
        }
        Ok(bands)
    }

    /// Takes back `band`, the next of its bands in order, with what was painted in it. Says
    /// whether it was the next.
    pub(crate) fn join(&mut self, band: Self) -> bool {
        self.data.join(band.data).is_ok()
    }

    /// Hands the band below the samples of this band's last line before `end` that it didn't
    /// have yet: they are painted, and nothing changes them before the bands are joined.
    pub(crate) fn hand_down(&mut self, end: usize) {
        let Some(below) = &mut self.seam.below else {
            return;
        };
        let (from, end) = (self.seam.handed, end.min(self.width));
        let Some(last) = self.data.len().checked_sub(self.width) else {
            return;
        };
        let Some(samples) = self.data.get(last + from..last + end) else {
            return;
        };
        if let Some(to) = below.get_mut(..samples.len()) {
            to.copy_from_slice(samples);
        }
        below.publish(samples.len());
        self.seam.handed = end;
    }
}
