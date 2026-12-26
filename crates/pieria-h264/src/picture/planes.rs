//! A picture's planes, whole or as a window of the rows being decoded.

use pieria_core::{Error, Limits};

use crate::sample::{Kept, Nine, Ten, Three, at_depth};

/// The bytes of rows a window may hold past those still needed before it lets go of them, as far
/// as [`LET_GO`] allows. Letting go moves the rows still held down, a copy within the nearest
/// caches; waiting longer goes round more memory. Eight rows of 1080p at 10 bits, five workers
/// each holding theirs, came to more than a small processor's caches hold.
const SLACK: usize = 1 << 16;

/// The fewest and the most macroblock rows a window lets go of at once: at least the pair an
/// MBAFF frame finishes together.
const LET_GO: (usize, usize) = (2, 8);

/// A picture's planes, 4:2:0, in whole macroblocks, with no padding: all of them,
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
    /// How many rows from `first` a window holds; the vectors may run past them, with lines
    /// of earlier rows nothing reads.
    held: usize,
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
            held: mbs_y,
            bits: S::BITS,
            ..Self::default()
        };
        for (plane, size) in S::planes_mut(&mut planes)
            .into_iter()
            .zip([luma, luma / 4, luma / 4])
        {
            *plane = vec![fill; size];
        }
        Ok(planes)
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
        at_depth!(self.bits, S => self.empty_whole::<S>());
    }

    /// Lets go of planes with room for the whole picture.
    fn empty_whole<S: Kept>(&mut self) {
        let whole = self.width * self.height;
        let sizes = [whole, whole / 4, whole / 4];
        for (plane, size) in S::planes_mut(self).into_iter().zip(sizes) {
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
        at_depth!(self.bits, S => self.grow::<S>(rows));
    }

    /// Room in the vectors for `rows` macroblock rows.
    fn grow<S: Kept>(&mut self, rows: usize) {
        let (w, cw) = (self.width, self.width / 2);
        let [y, cb, cr] = S::planes_mut(self);
        if y.len() >= rows * 16 * w {
            return;
        }
        y.resize(rows * 16 * w, S::default());
        cb.resize(rows * 8 * cw, S::default());
        cr.resize(rows * 8 * cw, S::default());
    }

    /// Lets go of the macroblock rows above `row`, which are published: once enough are
    /// ([`SLACK`], [`LET_GO`]), the rows still held move down to the start of the vectors.
    pub(crate) fn let_go(&mut self, row: usize) {
        let n = row.saturating_sub(self.first);
        let samples = self.width * 16 * 3 / 2;
        let bytes = samples * at_depth!(self.bits, S => size_of::<S>());
        if n < (SLACK / bytes.max(1)).clamp(LET_GO.0, LET_GO.1) {
            return;
        }
        let kept = self.held.saturating_sub(n);
        at_depth!(self.bits, S => self.move_down::<S>(n, kept));
        (self.first, self.held) = (row, kept);
    }

    /// Moves the `kept` macroblock rows after the first `n` to the start of the vectors.
    fn move_down<S: Kept>(&mut self, n: usize, kept: usize) {
        let (w, cw) = (self.width, self.width / 2);
        let lines = [16 * w, 8 * cw, 8 * cw];
        for (plane, line) in S::planes_mut(self).into_iter().zip(lines) {
            let (from, to) = (n * line, (n + kept) * line);
            if to <= plane.len() {
                plane.copy_within(from..to, 0);
            }
        }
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
