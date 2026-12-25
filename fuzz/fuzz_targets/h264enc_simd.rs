//! Runs pieria-h264enc's vector code and its twins in plain Rust on any samples and checks they
//! agree, bit for bit: the sums of absolute and of transformed differences of every size of
//! block, the samples at half places around one, both forward transforms, and the levels of any
//! coefficients.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_h264enc::twins::{self, Set};

/// What `of` gives, which must be the same with every instruction set.
fn same<T: PartialEq + std::fmt::Debug>(of: impl Fn(Set) -> T) {
    let all: Vec<T> = twins::sets().into_iter().map(of).collect();
    assert!(all.windows(2).all(|w| w[0] == w[1]), "{all:?}");
}

/// The measures of two blocks.
fn measures<const W: usize, const H: usize>(mut sample: impl FnMut() -> u8) {
    let [a, b]: [[[u8; W]; H]; 2] = [(); 2].map(|_| [(); H].map(|_| [(); W].map(|_| sample())));
    same(|at| twins::sad(at, &a, &b));
    same(|at| twins::satd(at, &a, &b));
    same(|at| twins::satd_8x8(at, &a, &b));
}

fuzz_target!(|data: &[u8]| {
    let Some((&[what, how], body)) = data.split_first_chunk::<2>() else {
        return;
    };
    if body.is_empty() {
        return;
    }
    let mut bytes = body.iter().copied().cycle();
    let mut sample = || bytes.next().unwrap_or(0);
    match what % 8 {
        0 => measures::<16, 16>(sample),
        1 => measures::<16, 8>(sample),
        2 => measures::<8, 16>(sample),
        3 => measures::<8, 8>(sample),
        4 => {
            let [a, b]: [[[u8; 4]; 4]; 2] =
                [(); 2].map(|_| [(); 4].map(|_| [(); 4].map(|_| sample())));
            same(|at| twins::satd_4x4(at, &a, &b));
        }
        5 => {
            let lines = [(); 23].map(|_| [(); 32].map(|_| sample()));
            let size = [(16, 16), (16, 8), (8, 16), (8, 8)][usize::from(how % 4)];
            let planes: Vec<_> = twins::sets()
                .into_iter()
                .map(|at| twins::halves(at, &lines, size))
                .collect();
            assert!(
                planes
                    .windows(2)
                    .all(|w| w[0].used(size) == w[1].used(size))
            );
        }
        6 => {
            // Residuals: differences of two samples.
            let mut apart = || i16::from(sample()) - i16::from(sample());
            let r = [(); 8].map(|_| [(); 8].map(|_| apart()));
            same(|at| twins::forward_8x8(at, &r));
            let r = [(); 4].map(|_| [(); 4].map(|_| apart()));
            same(|at| twins::forward_4x4(at, &r));
        }
        _ => {
            let mut number = || i16::from_le_bytes([sample(), sample()]);
            let bits = 15 + u32::from(how % 10);
            let rounding = ((1 << bits) / if how & 128 == 0 { 3 } else { 6 }, bits);
            let w = [(); 64].map(|_| number());
            // The multipliers there are go up to 13107.
            let by = [(); 64].map(|_| number() & 0x3FFF);
            same(|at| twins::levels(at, &w, &by, rounding));
            let [w, by] = [w, by].map(|v| std::array::from_fn::<i16, 16, _>(|i| v[i]));
            same(|at| twins::levels(at, &w, &by, rounding));
        }
    }
});
