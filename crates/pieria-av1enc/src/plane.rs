//! A plane of samples, with room past the frame's edge for the blocks that cross it, or a
//! window of one: the part a tile reconstructs, addressed as the whole plane is.

/// Samples of one plane, `stride` to a row; every sample is at most 16 bits. A window holds
/// only the samples from column `x0` and row `y0` on.
#[derive(Debug, Clone, Default)]
pub(crate) struct Plane {
    samples: Vec<u16>,
    stride: usize,
    x0: usize,
    y0: usize,
}

impl Plane {
    /// A plane of `width` × `rows` samples set to `fill`.
    pub(crate) fn new(width: usize, rows: usize, fill: u16) -> Self {
        Self {
            samples: vec![fill; width * rows],
            stride: width,
            x0: 0,
            y0: 0,
        }
    }

    /// The window of `width` × `rows` samples from column `x0` and row `y0` of a plane, set
    /// to 0.
    pub(crate) fn window(x0: usize, y0: usize, width: usize, rows: usize) -> Self {
        Self {
            x0,
            y0,
            ..Self::new(width, rows, 0)
        }
    }

    /// The window of `width` × `rows` samples from column `x0` and row `y0` of a plane, each
    /// row what `row` adds for its number to the samples so far: `width` samples, or it is
    /// cut or filled with zeros to them. No sample is set twice.
    pub(crate) fn gathered(
        (x0, y0): (usize, usize),
        (width, rows): (usize, usize),
        mut row: impl FnMut(usize, &mut Vec<u16>),
    ) -> Self {
        let mut samples = Vec::with_capacity(width * rows);
        for i in 0..rows {
            row(y0 + i, &mut samples);
            samples.resize((i + 1) * width, 0);
        }
        Self {
            samples,
            stride: width,
            x0,
            y0,
        }
    }

    /// Makes this the window of `width` × `rows` samples from column `x0` and row `y0` of
    /// a plane, its samples whatever the vector held, zeros where it held none.
    pub(crate) fn reset(&mut self, (x0, y0): (usize, usize), width: usize, rows: usize) {
        self.samples.resize(width * rows, 0);
        (self.stride, self.x0, self.y0) = (width, x0, y0);
    }

    /// Makes this an empty window whose rows start at column 0, the first at row `y0`, with
    /// room for `samples` samples and no more than it had or they take.
    pub(crate) fn start(&mut self, y0: usize, samples: usize) {
        self.samples.clear();
        self.samples.reserve_exact(samples);
        (self.stride, self.x0, self.y0) = (0, 0, y0);
    }

    /// Adds to this window those of `rows` that `held` holds, which are the ones after the
    /// window's last.
    pub(crate) fn append(&mut self, held: &impl Rows, rows: std::ops::Range<usize>) {
        let (samples, stride, y0) = held.rows_from();
        let at = |y: usize| (y.saturating_sub(y0) * stride).min(samples.len());
        let some = samples.get(at(rows.start)..at(rows.end));
        self.samples.extend_from_slice(some.unwrap_or(&[]));
        self.stride = stride;
    }

    /// A window of those of `rows` this holds, from its first column on.
    pub(crate) fn part(&self, rows: std::ops::Range<usize>) -> Self {
        let mut part = Self::default();
        part.start(rows.start, rows.len() * self.stride);
        part.append(self, rows);
        part
    }

    /// The largest sample held, 0 if there is none.
    pub(crate) fn most(&self) -> u16 {
        self.samples.iter().copied().fold(0, u16::max)
    }

    /// Copies into this window the samples of it that `band` holds.
    pub(crate) fn copy_held(&mut self, band: &Band<'_>) {
        let (stride, x0, y0) = (self.stride.max(1), self.x0, self.y0);
        for (i, into) in self.samples.chunks_mut(stride).enumerate() {
            let line = band.row(x0, y0 + i, into.len());
            if let Some(into) = into.get_mut(..line.len()) {
                into.copy_from_slice(line);
            }
        }
    }

    /// Copies the `w` columns from `x` of the rows both hold into `band`.
    pub(crate) fn copy_columns(&self, band: &mut Band<'_>, x: usize, w: usize) {
        for y in self.y0..self.y0 + self.rows() {
            let line = self.row(x, y, w);
            let into = band.row_mut(x, y, line.len());
            into.copy_from_slice(line.get(..into.len()).unwrap_or(&[]));
        }
    }

    /// How many samples a row holds.
    pub(crate) fn width(&self) -> usize {
        self.stride
    }

    /// The samples of a whole plane by rows, each of [`Plane::width`]; none for a window.
    pub(crate) fn whole(&self) -> Option<&[u16]> {
        (self.x0 == 0 && self.y0 == 0 && self.stride > 0).then_some(self.samples.as_slice())
    }

    /// Whether this is a whole plane of `width` × `rows` samples.
    pub(crate) fn is(&self, width: usize, rows: usize) -> bool {
        self.stride == width && self.whole().is_some_and(|s| s.len() == width * rows)
    }

    /// How many rows it holds.
    pub(crate) fn rows(&self) -> usize {
        self.samples.len().checked_div(self.stride).unwrap_or(0)
    }

    /// The column and the row just past the last ones held: a window's own, not its sizes.
    #[cfg(test)]
    pub(crate) fn end(&self) -> (usize, usize) {
        (self.x0 + self.stride, self.y0 + self.rows())
    }

    /// Where column `x` of row `y` is held, if it is.
    fn index(&self, x: usize, y: usize) -> Option<usize> {
        let (x, y) = (x.checked_sub(self.x0)?, y.checked_sub(self.y0)?);
        (x < self.stride).then_some(y * self.stride + x)
    }

    /// The sample at column `x`, row `y`, or 0 outside the plane.
    pub(crate) fn at(&self, x: usize, y: usize) -> i32 {
        self.index(x, y)
            .and_then(|i| self.samples.get(i))
            .map_or(0, |&s| i32::from(s))
    }

    /// The samples from column `x` of row `y` to `len` columns on, as far as the plane holds.
    fn span(&self, x: usize, y: usize, len: usize) -> std::ops::Range<usize> {
        let Some(start) = self.index(x, y) else {
            return 0..0;
        };
        let start = start.min(self.samples.len());
        let end = (start + len.min(self.stride - (x - self.x0))).min(self.samples.len());
        start..end
    }

    /// The samples from column `x` of row `y` to the plane's last, a row every
    /// [`Plane::width`]; none if the plane doesn't hold that sample.
    pub(crate) fn from(&self, x: usize, y: usize) -> &[u16] {
        let at = self.index(x, y).unwrap_or(usize::MAX);
        self.samples.get(at..).unwrap_or(&[])
    }

    /// Row `y`, from column `x`, `len` samples or as many as there are.
    pub(crate) fn row(&self, x: usize, y: usize, len: usize) -> &[u16] {
        self.samples.get(self.span(x, y, len)).unwrap_or(&[])
    }

    /// Sets the sample at column `x`, row `y` to `value`; nothing outside the plane.
    pub(crate) fn set(&mut self, x: usize, y: usize, value: u16) {
        if let Some(s) = self.index(x, y).and_then(|i| self.samples.get_mut(i)) {
            *s = value;
        }
    }

    /// Row `y` from column `x` for writing, `len` samples or as many as there are.
    pub(crate) fn row_mut(&mut self, x: usize, y: usize, len: usize) -> &mut [u16] {
        let span = self.span(x, y, len);
        self.samples.get_mut(span).unwrap_or(&mut [])
    }

    /// Copies this window's samples from row `from` on into `plane`, at the same places.
    pub(crate) fn copy_into(&self, plane: &mut impl Samples, from: usize) {
        for (i, line) in self.samples.chunks(self.stride.max(1)).enumerate() {
            if self.y0 + i < from {
                continue;
            }
            let dst = plane.row_mut(self.x0, self.y0 + i, line.len());
            let n = dst.len();
            dst.copy_from_slice(line.get(..n).unwrap_or(&[]));
        }
    }
}

/// Samples addressed by column and row: a [`Plane`], or a [`Band`] of one.
pub(crate) trait Samples {
    /// The sample at `x`, `y`; 0 outside.
    fn at(&self, x: usize, y: usize) -> i32;
    /// The samples of row `y` from column `x`, `len` of them or as many as the row holds.
    fn row(&self, x: usize, y: usize, len: usize) -> &[u16];
    /// Sets the sample at `x`, `y`, if it is held.
    fn set(&mut self, x: usize, y: usize, value: u16);
    /// [`Samples::row`], to change.
    fn row_mut(&mut self, x: usize, y: usize, len: usize) -> &mut [u16];
    /// The block of `width` × `rows` samples from column `x` of row `y`, with how far apart
    /// its rows start: from its first sample to its last, so every row but the last runs on
    /// past the block. None unless all of it is held, or if it is empty.
    fn block(&self, x: usize, y: usize, width: usize, rows: usize) -> Option<(&[u16], usize)>;
    /// [`Samples::block`], to change.
    fn block_mut(
        &mut self,
        x: usize,
        y: usize,
        width: usize,
        rows: usize,
    ) -> Option<(&mut [u16], usize)>;
}

/// Where a block of `width` × `rows` samples lies whose first is `dx` columns into the row
/// at `start`, in samples held `stride` to a row: none if a row doesn't hold its width, or
/// if the block is empty.
fn block_span(
    (start, dx): (usize, usize),
    stride: usize,
    width: usize,
    rows: usize,
) -> Option<std::ops::Range<usize>> {
    if width == 0 || dx + width > stride {
        return None;
    }
    Some(start..start + rows.checked_sub(1)? * stride + width)
}

impl Samples for Plane {
    fn at(&self, x: usize, y: usize) -> i32 {
        Plane::at(self, x, y)
    }

    fn row(&self, x: usize, y: usize, len: usize) -> &[u16] {
        Plane::row(self, x, y, len)
    }

    fn set(&mut self, x: usize, y: usize, value: u16) {
        Plane::set(self, x, y, value);
    }

    fn row_mut(&mut self, x: usize, y: usize, len: usize) -> &mut [u16] {
        Plane::row_mut(self, x, y, len)
    }

    fn block(&self, x: usize, y: usize, width: usize, rows: usize) -> Option<(&[u16], usize)> {
        let span = block_span((self.index(x, y)?, x - self.x0), self.stride, width, rows)?;
        Some((self.samples.get(span)?, self.stride))
    }

    fn block_mut(
        &mut self,
        x: usize,
        y: usize,
        width: usize,
        rows: usize,
    ) -> Option<(&mut [u16], usize)> {
        let span = block_span((self.index(x, y)?, x - self.x0), self.stride, width, rows)?;
        Some((self.samples.get_mut(span)?, self.stride))
    }
}

/// Some whole rows of a plane, borrowed to be changed while other bands of it are, and
/// addressed as the whole plane is.
#[derive(Debug)]
pub(crate) struct Band<'a> {
    samples: &'a mut [u16],
    stride: usize,
    x0: usize,
    y0: usize,
}

/// Samples held as whole rows of a plane.
pub(crate) trait Rows {
    /// The samples, how many a row has, and which row is the first.
    fn rows_from(&self) -> (&[u16], usize, usize);
}

impl Rows for Plane {
    fn rows_from(&self) -> (&[u16], usize, usize) {
        (&self.samples, self.stride, self.y0)
    }
}

impl Rows for Band<'_> {
    fn rows_from(&self) -> (&[u16], usize, usize) {
        (self.samples, self.stride, self.y0)
    }
}

impl Plane {
    /// The plane as bands of rows: the first of `first` rows, the others of `rows` each, the
    /// last of what is left.
    pub(crate) fn bands_mut(&mut self, first: usize, rows: usize) -> Vec<Band<'_>> {
        let (stride, x0, y0) = (self.stride, self.x0, self.y0);
        let cut = (first * stride).min(self.samples.len());
        let (head, rest) = self.samples.split_at_mut(cut);
        let band = |samples, y0| Band {
            samples,
            stride,
            x0,
            y0,
        };
        let others = rest.chunks_mut((rows * stride).max(1)).enumerate();
        std::iter::once(band(head, y0))
            .chain(others.map(|(i, samples)| band(samples, y0 + first + i * rows)))
            .collect()
    }
}

impl Band<'_> {
    /// Where the samples of row `y` from column `x` lie, `len` of them or as many as the row
    /// holds; nowhere outside the band.
    fn span(&self, x: usize, y: usize, len: usize) -> std::ops::Range<usize> {
        let (Some(dx), Some(dy)) = (x.checked_sub(self.x0), y.checked_sub(self.y0)) else {
            return 0..0;
        };
        if dx >= self.stride {
            return 0..0;
        }
        let start = (dy * self.stride + dx).min(self.samples.len());
        let end = (start + len.min(self.stride - dx)).min(self.samples.len());
        start..end
    }
}

impl Band<'_> {
    /// Where the sample at column `x` of row `y` would lie, and how many columns into its
    /// row; nowhere left of or above the band, or past a row's end.
    fn first(&self, x: usize, y: usize) -> Option<(usize, usize)> {
        let (dx, dy) = (x.checked_sub(self.x0)?, y.checked_sub(self.y0)?);
        (dx < self.stride).then_some((dy * self.stride + dx, dx))
    }

    /// Copies into the band the samples `plane` holds at the band's rows and columns.
    pub(crate) fn copy_from(&mut self, plane: &Plane) {
        let (stride, x0, y0) = (self.stride.max(1), self.x0, self.y0);
        for (i, into) in self.samples.chunks_mut(stride).enumerate() {
            let line = plane.row(x0, y0 + i, into.len());
            let n = into.len().min(line.len());
            if let (Some(into), Some(line)) = (into.get_mut(..n), line.get(..n)) {
                into.copy_from_slice(line);
            }
        }
    }
}

impl Samples for Band<'_> {
    fn at(&self, x: usize, y: usize) -> i32 {
        self.row(x, y, 1).first().map_or(0, |&s| i32::from(s))
    }

    fn row(&self, x: usize, y: usize, len: usize) -> &[u16] {
        self.samples.get(self.span(x, y, len)).unwrap_or(&[])
    }

    fn set(&mut self, x: usize, y: usize, value: u16) {
        if let Some(s) = self.row_mut(x, y, 1).first_mut() {
            *s = value;
        }
    }

    fn row_mut(&mut self, x: usize, y: usize, len: usize) -> &mut [u16] {
        let span = self.span(x, y, len);
        self.samples.get_mut(span).unwrap_or(&mut [])
    }

    fn block(&self, x: usize, y: usize, width: usize, rows: usize) -> Option<(&[u16], usize)> {
        let span = block_span(self.first(x, y)?, self.stride, width, rows)?;
        Some((self.samples.get(span)?, self.stride))
    }

    fn block_mut(
        &mut self,
        x: usize,
        y: usize,
        width: usize,
        rows: usize,
    ) -> Option<(&mut [u16], usize)> {
        let span = block_span(self.first(x, y)?, self.stride, width, rows)?;
        Some((self.samples.get_mut(span)?, self.stride))
    }
}

#[cfg(test)]
mod tests {
    use super::{Plane, Samples};

    #[test]
    fn a_window_joined_from_bands_takes_no_more_than_its_samples() {
        // Rows 6 to 19 of a plane in bands of eight, as a row's filters copy theirs: a part
        // of the first band, the second whole and a part of the third.
        let mut plane = Plane::new(6, 24, 0);
        for y in 0..24 {
            plane.row_mut(0, y, 6).fill(y as u16);
        }
        let mut window = Plane::default();
        window.start(6, 14 * 6);
        for band in plane.bands_mut(8, 8) {
            window.append(&band, 6..20);
        }
        assert_eq!(window.samples.capacity(), 14 * 6);
        assert_eq!((window.y0, window.rows(), window.width()), (6, 14, 6));
        for y in 6..20 {
            assert_eq!(window.row(0, y, 6), [y as u16; 6]);
        }
        let part = window.part(8..10);
        assert_eq!((part.y0, part.rows(), part.samples.capacity()), (8, 2, 12));
    }

    #[test]
    fn bands_hold_their_rows_of_the_plane_and_nothing_else() {
        let mut plane = Plane::new(6, 10, 0);
        for y in 0..10 {
            for x in 0..6 {
                plane.set(x, y, (10 * y + x) as u16);
            }
        }
        let whole = plane.clone();
        let mut bands = plane.bands_mut(4, 4);
        assert_eq!(bands.len(), 3);
        for (i, band) in bands.iter_mut().enumerate() {
            for y in 0..12 {
                let inside = y / 4 == i && y < 10;
                for x in 0..8 {
                    let held = if inside && x < 6 { whole.at(x, y) } else { 0 };
                    assert_eq!(band.at(x, y), held, "band {i} at {x}, {y}");
                }
                let row = if inside { whole.row(2, y, 9) } else { &[] };
                assert_eq!(band.row(2, y, 9), row);
            }
            // Setting outside the band changes nothing; inside, that sample.
            band.set(0, 4 * i + 4, 999);
            band.set(6, 4 * i, 999);
            band.set(5, 4 * i + 1, 7);
            band.row_mut(0, 4 * i, 2).fill(3);
        }
        for y in 0..10 {
            for x in 0..6 {
                let new = match (x, y % 4) {
                    (0 | 1, 0) => 3,
                    (5, 1) => 7,
                    _ => whole.at(x, y),
                };
                assert_eq!(plane.at(x, y), new, "at {x}, {y}");
            }
        }
    }

    /// What [`Samples::block`] gives of `p`, which holds the rows `rows` of `whole`,
    /// columns 8 to 13.
    fn check_blocks(p: &impl Samples, whole: &Plane, rows: std::ops::Range<usize>) {
        // Inside: from its first sample to its last, a row every 6.
        let (block, stride) = p.block(9, rows.start + 1, 3, 2).unwrap();
        assert_eq!((block.len(), stride), (9, 6));
        for row in 0..2 {
            for col in 0..3 {
                let held = whole.at(9 + col, rows.start + 1 + row);
                assert_eq!(i32::from(block[row * 6 + col]), held);
            }
        }
        // All that is held, and nothing wider, lower, further left, higher or empty.
        assert!(p.block(8, rows.start, 6, rows.len()).is_some());
        assert!(p.block(8, rows.start, 7, 1).is_none());
        assert!(p.block(12, rows.start, 3, 1).is_none());
        assert!(p.block(8, rows.start, 6, rows.len() + 1).is_none());
        assert!(p.block(8, rows.end, 1, 1).is_none());
        assert!(p.block(7, rows.start, 2, 1).is_none());
        assert!(p.block(8, rows.start - 1, 1, 1).is_none());
        assert!(p.block(8, rows.start, 0, 1).is_none());
        assert!(p.block(8, rows.start, 1, 0).is_none());
    }

    #[test]
    fn a_block_is_given_only_where_all_of_it_is_held() {
        // A window from column 8 and row 4, 6 samples wide and 12 rows, and its bands.
        let mut window = Plane::window(8, 4, 6, 12);
        for y in 4..16 {
            for x in 8..14 {
                window.set(x, y, (10 * y + x) as u16);
            }
        }
        let whole = window.clone();
        check_blocks(&window, &whole, 4..16);
        for (i, band) in window.bands_mut(4, 4).iter_mut().enumerate() {
            let rows = 4 + 4 * i..8 + 4 * i;
            check_blocks(band, &whole, rows.clone());
            // Changing a block changes those samples of the plane and no others.
            let (block, stride) = band.block_mut(13, rows.start, 1, 2).unwrap();
            assert_eq!((block.len(), stride), (7, 6));
            block[0] = 7;
            block[6] = 9;
        }
        for y in 4..16 {
            for x in 8..14 {
                let new = match (x, (y - 4) % 4) {
                    (13, 0) => 7,
                    (13, 1) => 9,
                    _ => whole.at(x, y),
                };
                assert_eq!(window.at(x, y), new, "at {x}, {y}");
            }
        }
        let (block, stride) = window.block_mut(8, 15, 6, 1).unwrap();
        assert_eq!((block.len(), stride), (6, 6));
    }
}
