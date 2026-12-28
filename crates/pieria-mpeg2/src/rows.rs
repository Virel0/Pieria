//! Decoding a picture's macroblock rows. Slices reset every predictor and stay within their
//! row (H.262 6.1.2), and a picture reads only its reference frames, so each row decodes apart
//! from the others: here one after another on the calling thread, or on worker threads
//! ([`crate::threaded`]).

use std::sync::Arc;

use pieria_core::Error;

use crate::frame::{Params, Planes, Refs, RowInfo};
use crate::macroblock::Ctx;
use crate::mpeg1;
use crate::picture::SliceRef;
use crate::slice;
use crate::tables::TABLES;
use crate::threaded::{Workers, threaded};

/// The slices of each row, in stream order: (row, start, end) sorted by row.
fn by_row(p: &Params, slices: &[SliceRef], data: &[u8]) -> Vec<(usize, usize, usize)> {
    let mut rows: Vec<(usize, usize, usize)> = slices
        .iter()
        .filter_map(|s| {
            let row = s.row(data, p.extended_rows);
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

/// Decodes the rows of `pic` into `planes`, noting what each found in `rows`: on `workers`, if any,
/// with what the calling thread does while they decode.
pub(crate) fn rows(
    workers: Option<(&mut Workers, &mut dyn FnMut())>,
    pic: &Picture<'_>,
    planes: &mut Planes,
    rows: &mut [RowInfo],
) -> Result<(), Error> {
    let order = by_row(pic.params, pic.slices, pic.data);
    // Whether slices may run on over rows, as MPEG-1's may.
    let running = pic.params.mpeg1.is_some() && !mpeg1::apart(pic.params, &order, pic.data);
    if let Some((w, meanwhile)) = workers {
        if !running {
            return threaded(w, pic, &order, (planes, rows), meanwhile);
        }
        meanwhile();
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
    if running {
        mpeg1::rows(&ctx, &order, pic.data, planes, rows);
        return Ok(());
    }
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
