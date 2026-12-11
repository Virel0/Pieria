//! Concealing macroblocks a picture's slices didn't decode: damaged ones, and those in no
//! slice at all. H.262 leaves concealment to the decoder (7.6.3.9); each such macroblock is
//! predicted from the nearest earlier reference frame, moved by the concealment motion vector
//! of the intra macroblock above it where there is one, as 7.6.3.9 suggests, or else not moved
//! at all; with no reference frame it is mid-grey.

use crate::frame::{Params, Planes, Refs, RowInfo};
use crate::macroblock::{Ctx, Mb};
use crate::motion::{Motion, Vectors};
use crate::reconstruct::prediction;
use crate::tables::{FORWARD, TABLES};

/// Conceals every macroblock of `frame` that `rows` doesn't mark decoded, predicting from
/// `from`; gives how many it concealed.
pub(crate) fn conceal(
    p: &Params,
    frame: &mut Planes,
    rows: &[RowInfo],
    from: Option<&Planes>,
) -> u32 {
    let mut count = 0;
    let parity = p.coding.structure.parity();
    for row in 0..p.mb_rows {
        let info = rows.get(row);
        let above = row.checked_sub(1).and_then(|r| rows.get(r));
        for col in 0..p.mb_width {
            if info
                .and_then(|i| i.decoded.get(col))
                .copied()
                .unwrap_or(false)
            {
                continue;
            }
            count += 1;
            let vector = above.and_then(|a| a.conceal.get(col)).copied().flatten();
            let [vx, vy, select] = vector.unwrap_or([0, 0, parity as i32]);
            let mut vectors = Vectors {
                select: [[select == 1; 2]; 2],
                ..Vectors::default()
            };
            vectors.v[0][0] = [vx, vy];
            let mb = Mb {
                kind: FORWARD,
                motion: if p.frame() {
                    Motion::Frame
                } else {
                    Motion::Field
                },
                field_dct: false,
                vectors,
                coded: 0,
            };
            let ctx = Ctx {
                p,
                refs: Refs {
                    forward: from,
                    backward: None,
                    own: None,
                },
                t: &TABLES,
            };
            let mut out = p.row_out(frame, row);
            if from.is_none() || prediction(&ctx, &mb, col, row, &mut out).is_err() {
                grey(p, &mut out, col);
            }
        }
    }
    count
}

/// Fills the macroblock at column `col` of a row with mid-grey.
fn grey(p: &Params, out: &mut crate::frame::Out<'_>, col: usize) {
    for (plane, (data, &stride)) in out.planes.iter_mut().zip(&out.stride).enumerate() {
        let (w, h) = if plane == 0 {
            (16, 16)
        } else {
            (8, p.chroma_lines())
        };
        for line in 0..h {
            let at = line * stride + col * w;
            if let Some(s) = data.get_mut(at..at + w) {
                s.fill(128);
            }
        }
    }
}
