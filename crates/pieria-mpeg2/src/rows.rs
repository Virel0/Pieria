//! Decoding a picture's macroblock rows. Slices reset every predictor and stay within their
//! row (H.262 6.1.2), and a picture reads only its reference frames, so each row decodes apart
//! from the others: here one after another on the calling thread, or on worker threads
//! ([`crate::threaded`]).

use std::sync::Arc;

use pieria_core::Error;

use crate::frame::{Params, Planes, Refs, RowInfo};
use crate::macroblock::Ctx;
use crate::picture::SliceRef;
use crate::slice;
use crate::tables::TABLES;
use crate::threaded::{Workers, threaded};

/// The slices of each row, in stream order: (row, start, end) sorted by row.
fn by_row(p: &Params, slices: &[SliceRef], data: &[u8]) -> Vec<(usize, usize, usize)> {
    let mut rows: Vec<(usize, usize, usize)> = slices
        .iter()
        .filter_map(|s| {
            let mut row = usize::from(s.code) - 1;
            if p.extended_rows {
                // slice_vertical_position_extension: the slice's first three bits (6.3.16).
                row += usize::from(data.get(s.start).copied().unwrap_or(0) >> 5) << 7;
            }
            (row < p.mb_rows && s.start <= s.end).then_some((row, s.start, s.end))
        })
        .collect();
    rows.sort_by_key(|r| r.0);
    rows
}

/// What [`rows`] decodes: a picture, its reference frames, its slices and their bytes.
pub(crate) struct Picture<'a> {
    pub(crate) params: &'a Params,
    pub(crate) refs: [Option<&'a Arc<Planes>>; 3],
    pub(crate) slices: &'a [SliceRef],
    pub(crate) data: &'a [u8],
}

/// Decodes the rows of `pic` into `planes`, noting what each found in `rows`.
pub(crate) fn rows(
    workers: Option<&mut Workers>,
    pic: &Picture<'_>,
    planes: &mut Planes,
    rows: &mut [RowInfo],
) -> Result<(), Error> {
    let order = by_row(pic.params, pic.slices, pic.data);
    if let Some(w) = workers {
        return threaded(w, pic, &order, planes, rows);
    }
    let [forward, backward, own] = pic.refs;
    let ctx = Ctx {
        p: pic.params,
        refs: Refs {
            forward: forward.map(|a| &**a),
            backward: backward.map(|a| &**a),
            own: own.map(|a| &**a),
        },
        t: &TABLES,
    };
    let mut next = order.iter().peekable();
    for (row, info) in rows.iter_mut().enumerate() {
        let mut out = pic.params.row_out(planes, row);
        let mut mine = Vec::new();
        while let Some(&&(r, start, end)) = next.peek() {
            if r != row {
                break;
            }
            mine.push(pic.data.get(start..end).unwrap_or_default());
            next.next();
        }
        slice::row(&ctx, mine.into_iter(), row, &mut out, info);
    }
    Ok(())
}
