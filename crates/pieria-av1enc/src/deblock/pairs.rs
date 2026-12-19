//! Two edges side by side filtered as one edge of eight lines, where both are filtered and
//! at the same size, which is nearly everywhere: a luma block is 8 × 8 or more, so each of
//! its edges is two or more edges of four lines with the same blocks either side. Edges of
//! one pass may be filtered in any order (7.14.1), and each line reads and changes only its
//! own samples, so the samples are those of the edges filtered one by one.

use std::ops::Range;

use super::pass::Pass;
use crate::plane::Samples;

/// The vertical edges of the rows `row` and `below` at the columns `cols`, `below` being the
/// next row that holds edges: each row's edges from left to right, as one edge reads what
/// the edge before it in its row changed, and the two rows' edges at one column together
/// where both are filtered at one size.
pub(super) fn rows(
    p: &mut impl Samples,
    job: &Pass<'_>,
    (row, below): (usize, usize),
    cols: Range<usize>,
) {
    // Where each row's next edge can lie.
    let (mut upper, mut lower) = (cols.start, cols.start);
    loop {
        let col = upper.min(lower);
        if col >= cols.end {
            break;
        }
        let first = (upper == col).then(|| job.find(row, col));
        let second = match first {
            Some(found) if lower == col && job.shared(row) => Some(found),
            _ => (lower == col).then(|| job.find(below, col)),
        };
        let together = match (first, second) {
            (Some((Some(a), _)), Some((Some(b), _))) if a == b => job.pair(p, (row, col), a),
            _ => false,
        };
        if let Some((size, step)) = first {
            if let (Some(size), false) = (size, together) {
                job.edge(p, (row, col), size);
            }
            upper += step;
        }
        if let Some((size, step)) = second {
            if let (Some(size), false) = (size, together) {
                job.edge(p, (below, col), size);
            }
            lower += step;
        }
    }
}

/// The horizontal edges of `row` at the columns `cols`: an edge and the one beside it
/// together where both are filtered at one size.
pub(super) fn along(p: &mut impl Samples, job: &Pass<'_>, row: usize, cols: Range<usize>) {
    let mut col = cols.start;
    while col < cols.end {
        let (size, step) = job.find(row, col);
        let beside = col + step;
        let Some(size) = size else {
            col = beside;
            continue;
        };
        if beside >= cols.end {
            job.edge(p, (row, col), size);
            break;
        }
        // A filtered horizontal edge is followed by the next place an edge can lie.
        let (other, step) = if job.shared(col) {
            (Some(size), step)
        } else {
            job.find(row, beside)
        };
        if !(other == Some(size) && job.pair(p, (row, col), size)) {
            job.edge(p, (row, col), size);
            if let Some(other) = other {
                job.edge(p, (row, beside), other);
            }
        }
        col = beside + step;
    }
}
