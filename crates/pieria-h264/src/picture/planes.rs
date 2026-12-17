//! A picture's planes, whole or as a window of the rows being decoded.

use pieria_core::{Error, Limits};

/// How many macroblock rows a window lets go of at once, so it moves its rows down rarely.
const LET_GO: usize = 8;

/// A picture's planes at 8 bits, 4:2:0, in whole macroblocks, with no padding: all of them,
/// or, for a picture whose rows go out to other threads as they are finished, a window of the
/// rows from `first` on (`docs/decisions/h264-cpu-decoder.md`), which the decoding fills as it
/// goes down and lets go of above once the rows are published, as nothing reads or writes a
/// published row again. Offsets into the vectors are taken from the window's first row
/// ([`Planes::base`]).
#[derive(Debug, Clone, Default)]
pub(crate) struct Planes {
    pub(crate) y: Vec<u8>,
    pub(crate) cb: Vec<u8>,
    pub(crate) cr: Vec<u8>,
    /// The luma width and height in samples.
    pub(crate) width: usize,
    pub(crate) height: usize,
    /// The first macroblock row held: 0 for whole planes.
    pub(crate) first: usize,
    /// How many rows from `first` a window holds; the vectors may run past them, with lines
    /// of earlier rows nothing reads.
    held: usize,
}

impl Planes {
    /// Planes of `mbs_x` by `mbs_y` macroblocks, each held within `limits`, all `fill`.
    pub(crate) fn new(
        mbs_x: usize,
        mbs_y: usize,
        fill: u8,
        limits: &Limits,
    ) -> Result<Self, Error> {
        let (width, height) = (mbs_x * 16, mbs_y * 16);
        let luma = limits.allocation((width * height) as u64, 0)?;
        let chroma = luma / 4;
        Ok(Self {
            y: vec![fill; luma],
            cb: vec![fill; chroma],
            cr: vec![fill; chroma],
            width,
            height,
            first: 0,
            held: mbs_y,
        })
    }

    /// Whether the rows held reach past macroblock address `mb`, in raster order: whole
    /// planes hold every macroblock.
    #[inline]
    pub(crate) fn holds(&self, mb: usize) -> bool {
        mb < (self.first + self.held) * (self.width / 16)
    }

    /// Where the window starts in a plane `width` wide with `n` lines to a macroblock row: the
    /// offset of its first row, to take from offsets in the whole plane.
    #[inline]
    pub(crate) fn base(&self, width: usize, n: usize) -> usize {
        self.first * n * width
    }

    /// Starts a window at the top of a picture of `mbs_x` by `mbs_y` macroblocks, nothing held
    /// yet; the vectors keep their room and lines, which nothing reads before it writes them.
    pub(crate) fn window(&mut self, mbs_x: usize, mbs_y: usize) {
        (self.width, self.height, self.first, self.held) = (mbs_x * 16, mbs_y * 16, 0, 0);
        let whole = mbs_x * mbs_y * 256;
        for (plane, size) in [
            (&mut self.y, whole),
            (&mut self.cb, whole / 4),
            (&mut self.cr, whole / 4),
        ] {
            // Room for the whole picture, as a new picture's planes have, is let go: a window
            // grows only as far as its rows reach.
            if plane.len() >= size {
                *plane = Vec::new();
            }
        }
    }

    /// Holds the macroblock rows up to `end` (within the picture): the vectors grow, with zero
    /// lines, only past the most rows held before.
    pub(crate) fn cover(&mut self, end: usize) {
        let rows = end.min(self.height / 16).saturating_sub(self.first);
        if rows <= self.held {
            return;
        }
        self.held = rows;
        let (w, cw) = (self.width, self.width / 2);
        if self.y.len() >= rows * 16 * w {
            return;
        }
        self.y.resize(rows * 16 * w, 0);
        self.cb.resize(rows * 8 * cw, 0);
        self.cr.resize(rows * 8 * cw, 0);
    }

    /// Lets go of the macroblock rows above `row`, which are published: once [`LET_GO`] rows
    /// or more are, the rows still held move down to the start of the vectors.
    pub(crate) fn let_go(&mut self, row: usize) {
        let n = row.saturating_sub(self.first);
        if n < LET_GO {
            return;
        }
        let (w, cw) = (self.width, self.width / 2);
        let kept = self.held.saturating_sub(n);
        for (plane, line) in [
            (&mut self.y, 16 * w),
            (&mut self.cb, 8 * cw),
            (&mut self.cr, 8 * cw),
        ] {
            let (from, to) = (n * line, (n + kept) * line);
            if to <= plane.len() {
                plane.copy_within(from..to, 0);
            }
        }
        (self.first, self.held) = (row, kept);
    }
}

/// Offset `at` of a whole plane in the planes as held, whose window starts at `base`. Nothing
/// asks for an offset above the window, as rows are let go of only once published: a build with
/// debug assertions, as the tests are, stops there; others give one past any plane, so nothing
/// is read or written there.
#[inline]
pub(crate) fn held(at: usize, base: usize) -> usize {
    debug_assert!(
        at >= base,
        "a row let go of before it was finished: {at} < {base}"
    );
    at.checked_sub(base).unwrap_or(usize::MAX / 4)
}
