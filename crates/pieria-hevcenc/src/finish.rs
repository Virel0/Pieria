//! Finishing a picture's rows once they are coded, from the top down: the deblocking filter
//! across the edge between two rows, then sample adaptive offset of the upper one and its part
//! of the stream, which the offsets are part of.
//!
//! A row waits for the one below, whose first lines the filter and the offsets of its own last
//! lines read. The deblocking filter alone has it wait as long, so the pictures predicted from
//! this one follow as closely with offsets as without.

use std::sync::atomic::Ordering;

use crate::cabac::{BIT, Coder, Contexts};
use crate::deblock;
use crate::picture::Picture;
use crate::plane::Strip;
use crate::row::Row;
use crate::sample::Sample;
use crate::sao::{Around, Offsets};
use crate::tables::contexts::initial;

/// What finishing a row takes from those before it.
#[derive(Debug)]
pub(crate) struct Finish<T> {
    /// The row that waits for the next.
    before: Option<Box<Row<T>>>,
    /// The offsets of the last finished row's coding tree blocks.
    offsets: Vec<Offsets>,
    /// The context variables after its second one, with which the next row starts (9.3.2.4),
    /// if it has two.
    contexts: Option<Contexts>,
    /// The bits the picture's offsets took so far, in [`BIT`]s.
    taken: u64,
}

impl<T: Sample> Finish<T> {
    /// Before the first row.
    pub(crate) fn new() -> Self {
        Self {
            before: None,
            offsets: Vec::new(),
            contexts: None,
            taken: 0,
        }
    }

    /// Takes row `number` of `pic`, deblocked but for its upper edge, and finishes the one
    /// before it, or itself too if it is the last.
    pub(crate) fn row(&mut self, pic: &Picture<T>, number: usize, mut row: Box<Row<T>>) {
        if let Some(mut above) = self.before.take() {
            deblock::between(&mut above.strip, &mut row, &pic.lists);
            row.strip.follow(&above.strip);
            self.done(pic, number - 1, above, Some(&row.strip));
        }
        if number + 1 == pic.rows.len() {
            self.done(pic, number, row, None);
        } else {
            self.before = Some(row);
        }
    }

    /// Finishes `row`, which is deblocked, as is the row `below`.
    fn done(
        &mut self,
        pic: &Picture<T>,
        number: usize,
        mut row: Box<Row<T>>,
        below: Option<&Strip<T>>,
    ) {
        let around = Around { pic, number, below };
        let fresh = || initial(pic.header.kind, i32::from(pic.header.qp));
        let mut coder = Coder::new(self.contexts.take().unwrap_or_else(fresh));
        let columns = pic.shape.columns();
        // Offsets aren't in the count a picture is held to its bits by, which leaves a tenth:
        // half of that is for them, and no more of it by any row than its share.
        let share = pic.most / 20 / pic.rows.len().max(1) as u64;
        let may = share.saturating_mul((number + 1) as u64 * BIT);
        let mut offsets: Vec<Offsets> = Vec::with_capacity(columns);
        let mut bytes = None;
        for column in 0..columns {
            if pic.header.offset() {
                let near = [offsets.last().copied(), self.offsets.get(column).copied()];
                let contexts = coder.contexts;
                let qp = row.quantised.get(column).copied().unwrap_or(pic.header.qp);
                let at = (column, (self.taken <= may).then_some(qp));
                let (own, bits) = around.choose(&row.strip, at, &near, &contexts, &mut coder);
                self.taken += bits;
                offsets.push(own);
            }
            row.bins.give(column, &mut coder);
            debug_assert!(
                pic.rows
                    .get(number)
                    .and_then(|r| r.below.get(column)?.get())
                    .is_some_and(|b| b.contexts.iter().skip(2).eq(coder.contexts.iter().skip(2))),
                "bits counted for other bins"
            );
            let ends_row = column + 1 == columns;
            let ends_picture = ends_row && number + 1 == pic.rows.len();
            bytes = coder.terminate(ends_picture);
            if ends_row && !ends_picture {
                bytes = coder.terminate(true);
            }
            if column == 1 {
                self.contexts = Some(coder.contexts);
            }
        }
        around.add(&mut row.strip, &offsets);
        self.offsets = offsets;
        let mut strip = row.strip;
        strip.pad_out();
        if let Some(slot) = pic.strips.get(number) {
            let _ = slot.set(strip);
        }
        pic.filtered.fetch_add(1, Ordering::AcqRel);
        if let (Some(shared), Some(bytes)) = (pic.rows.get(number), bytes) {
            let _ = shared.bytes.set(bytes);
            pic.uncoded.fetch_sub(1, Ordering::AcqRel);
        }
    }
}
