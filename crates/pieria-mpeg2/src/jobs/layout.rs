//! A picture's slices laid out for a job: those the stream has, in order, and the ones made up for
//! what they leave.

use std::ops::Range;

use super::Slice;
use crate::bits::Bits;
use crate::filler::{self, Shows};
use crate::frame::{Params, Refs};
use crate::headers::{Coding, PictureType};
use crate::macroblock::Ctx;
use crate::picture::SliceRef;
use crate::slice;
use crate::tables::TABLES;
use crate::through::through;

/// A slice read from the stream.
pub(super) struct Read<'a> {
    /// Its bytes after its start code, as far as they are kept, and which bits of the last are.
    bytes: &'a [u8],
    last: u8,
    slice: Slice,
    /// Where it was read through, the column after its last macroblock.
    until: Option<usize>,
    /// Whether damage follows what is kept.
    cut: bool,
}

/// The slices being laid out for a job.
pub(super) struct Layout<'a> {
    pub(super) kind: PictureType,
    pub(super) coding: &'a Coding,
    pub(super) shows: Shows,
    /// Macroblocks in a row, and rows.
    pub(super) size: (usize, usize),
    pub(super) extended_rows: bool,
    pub(super) slices: Vec<Slice>,
    pub(super) data: Vec<u8>,
    /// How many macroblocks were made up.
    pub(super) filled: u32,
}

impl Layout<'_> {
    /// Lays `read` out in order, making up what comes before each row's first and, of slices read
    /// through, what they leave between them and after them; gives how many of them it kept whole:
    /// one not after the slice before it is damage (6.1.2).
    pub(super) fn lay_out(&mut self, read: &[Read<'_>]) -> usize {
        let (width, rows) = self.size;
        let mut kept = 0;
        // The first row not begun, and the last slice's place.
        let mut next = 0;
        let mut before = None;
        // The row and the column a slice read through reached.
        let mut reached: Option<(usize, usize)> = None;
        for Read {
            bytes,
            last,
            slice,
            until,
            cut,
        } in read
        {
            let (row, column) = (slice.row as usize, slice.column as usize);
            let place = Some((row, column));
            let covered = reached.filter(|&(r, _)| r == row).map(|(_, until)| until);
            if row >= rows || place <= before || covered.is_some_and(|until| column < until) {
                continue;
            }
            if row >= next {
                if let Some((row, until)) = reached {
                    self.fill(row, until..width);
                }
                for r in next..row {
                    self.fill(r, 0..width);
                }
                self.fill(row, 0..column);
                next = row + 1;
            } else if let Some(until) = covered {
                self.fill(row, until..column);
            }
            before = place;
            self.add((bytes, *last), *slice);
            reached = until.map(|until| (row, until));
            kept += usize::from(!cut);
        }
        if let Some((row, until)) = reached {
            self.fill(row, until..width);
        }
        for r in next..rows {
            self.fill(r, 0..width);
        }
        kept
    }

    /// Adds a slice: its bytes after the start code, the bits of the last byte that are its, and what
    /// its header says.
    fn add(&mut self, (bytes, last): (&[u8], u8), mut slice: Slice) {
        slice.offset = u32::try_from(self.data.len()).unwrap_or(u32::MAX);
        slice.size = u32::try_from(bytes.len() + 4).unwrap_or(u32::MAX);
        // Above 2800 lines the row's high bits are in the slice itself (6.3.16).
        let row = if self.extended_rows {
            slice.row % 128
        } else {
            slice.row
        };
        let code = u8::try_from(row + 1).unwrap_or(1);
        self.data.extend_from_slice(&[0, 0, 1, code]);
        self.data.extend_from_slice(bytes);
        if let Some(end) = self.data.last_mut() {
            *end &= last;
        }
        self.slices.push(slice);
    }

    /// Makes up the macroblocks of `row` in `columns`.
    fn fill(&mut self, row: usize, columns: Range<usize>) {
        if columns.is_empty() {
            return;
        }
        let picture = (self.kind, self.coding);
        let (bytes, header_bits) = filler::slice_of(
            picture,
            (row, columns.clone()),
            self.shows,
            self.extended_rows,
        );
        let slice = Slice {
            offset: 0,
            size: 0,
            header_bits,
            row: u32::try_from(row).unwrap_or(0),
            column: u32::try_from(columns.start).unwrap_or(0),
            scale_code: 1,
            intra: false,
        };
        self.add((&bytes, 0xFF), slice);
        self.filled += u32::try_from(columns.len()).unwrap_or(u32::MAX);
    }
}

/// Reads the header and the first address of the slice at `at` in `data`, of a picture of `p`; none
/// where they can't be.
pub(super) fn read<'a>(p: &Params, at: &SliceRef, data: &'a [u8]) -> Option<Read<'a>> {
    let bytes = data.get(at.start..at.end)?;
    let mut bits = Bits::new(bytes);
    let header = slice::header(&mut bits, p.extended_rows).ok()?;
    let header_bits = u32::try_from(bits.position()).ok()?;
    let column = slice::address_increment(&mut bits, p.mb_width).ok()? - 1;
    let slice = Slice {
        offset: 0,
        size: 0,
        header_bits,
        row: u32::try_from(at.row(data, p.extended_rows)).ok()?,
        column: u32::try_from(column).ok()?,
        scale_code: header.scale_code,
        intra: header.intra,
    };
    (column < p.mb_width && !bits.overrun()).then_some(Read {
        bytes,
        last: 0xFF,
        slice,
        until: None,
        cut: false,
    })
}

impl Read<'_> {
    /// Reads the slice through ([`through`]) and keeps what of it can be; none where nothing can.
    pub(super) fn through(mut self, p: &Params, alone: bool) -> Option<Self> {
        let ctx = Ctx {
            p,
            refs: Refs::default(),
            t: &TABLES,
        };
        let got = through(&ctx, self.bytes, self.slice.row as usize, alone);
        if got.until == 0 {
            return None;
        }
        self.bytes = self.bytes.get(..got.bits.div_ceil(8))?;
        // Damage's first bits may share the last macroblock's last byte: zeros end a slice.
        self.last = match got.bits % 8 {
            0 => 0xFF,
            used => !(0xFF >> used),
        };
        self.until = Some(got.until);
        self.cut = !got.whole;
        Some(self)
    }
}
