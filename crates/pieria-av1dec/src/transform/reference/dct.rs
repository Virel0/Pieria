//! The inverse DCT process (7.13.2.3), its steps in the specification's order.

use super::{Row, b, brev, h};
use crate::util::{at, put};

/// The inverse DCT array permutation process, then the inverse DCT of an array of `1 << n`
/// entries, `n` from 2 to 6, clamping to `r` bits.
pub(in crate::transform) fn inverse(row: &mut Row, n: u32, r: u32) {
    let copy = *row;
    for i in 0..1usize << n {
        put(row, i, at(&copy, brev(n, i)));
    }
    first_stages(row, n, r);
    middle_stages(row, n, r);
    last_stages(row, n, r);
}

/// The first ten lines of the process's list after the permutation.
fn first_stages(row: &mut Row, n: u32, r: u32) {
    if n == 6 {
        for i in 0..16 {
            b(row, 32 + i, 63 - i, 63 - 4 * brev(4, i) as i32, false, r);
        }
    }
    if n >= 5 {
        for i in 0..8 {
            b(
                row,
                16 + i,
                31 - i,
                6 + ((brev(3, 7 - i) as i32) << 3),
                false,
                r,
            );
        }
    }
    if n == 6 {
        for i in 0..16 {
            h(row, 32 + i * 2, 33 + i * 2, i & 1 == 1, r);
        }
    }
    if n >= 4 {
        for i in 0..4 {
            b(
                row,
                8 + i,
                15 - i,
                12 + ((brev(2, 3 - i) as i32) << 4),
                false,
                r,
            );
        }
    }
    if n >= 5 {
        for i in 0..8 {
            h(row, 16 + 2 * i, 17 + 2 * i, i & 1 == 1, r);
        }
    }
    if n == 6 {
        for i in 0..4 {
            for j in 0..2 {
                let angle = 60 - 16 * brev(2, i) as i32 + 64 * j as i32;
                b(row, 62 - i * 4 - j, 33 + i * 4 + j, angle, true, r);
            }
        }
    }
    if n >= 3 {
        for i in 0..2 {
            b(row, 4 + i, 7 - i, 56 - 32 * i as i32, false, r);
        }
    }
    if n >= 4 {
        for i in 0..4 {
            h(row, 8 + 2 * i, 9 + 2 * i, i & 1 == 1, r);
        }
    }
    if n >= 5 {
        for i in 0..2 {
            for j in 0..2 {
                let angle = 24 + ((j as i32) << 6) + ((1 - i as i32) << 5);
                b(row, 30 - 4 * i - j, 17 + 4 * i + j, angle, true, r);
            }
        }
    }
    if n == 6 {
        for i in 0..8 {
            for j in 0..2 {
                h(row, 32 + i * 4 + j, 35 + i * 4 - j, i & 1 == 1, r);
            }
        }
    }
}

/// The next ten lines.
fn middle_stages(row: &mut Row, n: u32, r: u32) {
    for i in 0..2 {
        b(row, 2 * i, 2 * i + 1, 32 + 16 * i as i32, i == 0, r);
    }
    if n >= 3 {
        for i in 0..2 {
            h(row, 4 + 2 * i, 5 + 2 * i, i == 1, r);
        }
    }
    if n >= 4 {
        for i in 0..2 {
            b(row, 14 - i, 9 + i, 48 + 64 * i as i32, true, r);
        }
    }
    if n >= 5 {
        for i in 0..4 {
            for j in 0..2 {
                h(row, 16 + 4 * i + j, 19 + 4 * i - j, i & 1 == 1, r);
            }
        }
    }
    if n == 6 {
        for i in 0..2 {
            for j in 0..4 {
                let angle = 56 - 32 * i as i32 + (j as i32 >> 1) * 64;
                b(row, 61 - i * 8 - j, 34 + i * 8 + j, angle, true, r);
            }
        }
    }
    for i in 0..2 {
        h(row, i, 3 - i, false, r);
    }
    if n >= 3 {
        b(row, 6, 5, 32, true, r);
    }
    if n >= 4 {
        for i in 0..2 {
            for j in 0..2 {
                h(row, 8 + 4 * i + j, 11 + 4 * i - j, i == 1, r);
            }
        }
    }
    if n >= 5 {
        for i in 0..4 {
            b(row, 29 - i, 18 + i, 48 + (i as i32 >> 1) * 64, true, r);
        }
    }
    if n == 6 {
        for i in 0..4 {
            for j in 0..4 {
                h(row, 32 + 8 * i + j, 39 + 8 * i - j, i & 1 == 1, r);
            }
        }
    }
}

/// The last ten lines.
fn last_stages(row: &mut Row, n: u32, r: u32) {
    if n >= 3 {
        for i in 0..4 {
            h(row, i, 7 - i, false, r);
        }
    }
    if n >= 4 {
        for i in 0..2 {
            b(row, 13 - i, 10 + i, 32, true, r);
        }
    }
    if n >= 5 {
        for i in 0..2 {
            for j in 0..4 {
                h(row, 16 + i * 8 + j, 23 + i * 8 - j, i == 1, r);
            }
        }
    }
    if n == 6 {
        for i in 0..8 {
            b(row, 59 - i, 36 + i, if i < 4 { 48 } else { 112 }, true, r);
        }
    }
    if n >= 4 {
        for i in 0..8 {
            h(row, i, 15 - i, false, r);
        }
    }
    if n >= 5 {
        for i in 0..4 {
            b(row, 27 - i, 20 + i, 32, true, r);
        }
    }
    if n == 6 {
        for i in 0..8 {
            h(row, 32 + i, 47 - i, false, r);
            h(row, 48 + i, 63 - i, true, r);
        }
    }
    if n >= 5 {
        for i in 0..16 {
            h(row, i, 31 - i, false, r);
        }
    }
    if n == 6 {
        for i in 0..8 {
            b(row, 55 - i, 40 + i, 32, true, r);
        }
    }
    if n == 6 {
        for i in 0..32 {
            h(row, i, 63 - i, false, r);
        }
    }
}
