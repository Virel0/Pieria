//! A picture's planes, whole or from the first row other threads can't read yet.

use pieria_core::{Error, Limits};

use crate::frame::shared::Rest;
use crate::sample::{Kept, Nine, Ten, Three, at_depth};

/// A picture's planes, 4:2:0, in whole macroblocks, with no padding: all of them, or, for a picture
/// whose rows other threads read as they are finished, the rows from `first` on
/// (`docs/decisions/h264-shared-planes.md`). Those above are handed on, and nothing reads or writes
/// them here again. Offsets into the planes are taken from their first row ([`Planes::base`]).
#[derive(Debug, Default)]
pub(crate) struct Planes {
    pub(crate) y: Rest<u8>,
    pub(crate) cb: Rest<u8>,
    pub(crate) cr: Rest<u8>,
    /// Y, Cb and Cr of a picture of 9 bits, or of 10: those of the other depths are empty.
    pub(crate) nine: Three<Nine>,
    pub(crate) ten: Three<Ten>,
    /// Bits per sample.
    bits: u32,
    /// The luma width and height in samples.
    pub(crate) width: usize,
    pub(crate) height: usize,
    /// The first macroblock row held: 0 for whole planes.
    pub(crate) first: usize,
}

impl Planes {
    /// Planes of `mbs_x` by `mbs_y` macroblocks, each held within `limits`, all `fill`.
    pub(crate) fn new<S: Kept>(
        mbs_x: usize,
        mbs_y: usize,
        fill: S,
        limits: &Limits,
    ) -> Result<Self, Error> {
        let (width, height) = (mbs_x * 16, mbs_y * 16);
        limits.allocation((width * height * size_of::<S>()) as u64, 0)?;
        let luma = width * height;
        let mut planes = Self {
            width,
            height,
            bits: S::BITS,
            ..Self::default()
        };
        for (plane, size) in S::planes_mut(&mut planes)
            .into_iter()
            .zip([luma, luma / 4, luma / 4])
        {
            *plane = vec![fill; size].into();
        }
        Ok(planes)
    }

    /// Where the rows held start in a plane `width` wide with `n` lines to a macroblock row: the
    /// offset of the first, to take from offsets in the whole plane.
    #[inline]
    pub(crate) fn base(&self, width: usize, n: usize) -> usize {
        self.first * n * width
    }

    /// Takes `planes`, of a picture of `mbs_x` by `mbs_y` macroblocks, to decode it into.
    pub(crate) fn lend<S: Kept>(&mut self, mbs_x: usize, mbs_y: usize, planes: Three<S>) {
        *self = Self {
            width: mbs_x * 16,
            height: mbs_y * 16,
            bits: S::BITS,
            ..Self::default()
        };
        for (own, plane) in S::planes_mut(self).into_iter().zip(planes) {
            *own = plane;
        }
    }

    /// Hands on the macroblock rows above `row` to the threads reading the picture: they are
    /// final.
    pub(crate) fn hand_on(&mut self, row: usize) {
        at_depth!(self.bits, S => self.hand_on_of::<S>(row));
    }

    /// [`Planes::hand_on`] of samples `S`.
    fn hand_on_of<S: Kept>(&mut self, row: usize) {
        let n = row.saturating_sub(self.first);
        let (w, cw) = (self.width, self.width / 2);
        for (plane, line) in S::planes_mut(self)
            .into_iter()
            .zip([16 * w, 8 * cw, 8 * cw])
        {
            plane.hand_on(n * line);
        }
        self.first += n;
    }
}

/// Offset `at` of a whole plane in the planes as held, which start at `base`. Nothing asks for an
/// offset above them, as only finished rows are handed on: a build with debug assertions, as the
/// tests are, stops there; others give one past any plane, so nothing is read or written there.
#[inline]
pub(crate) fn held(at: usize, base: usize) -> usize {
    debug_assert!(
        at >= base,
        "a row handed on before it was finished: {at} < {base}"
    );
    at.checked_sub(base).unwrap_or(usize::MAX / 4)
}
