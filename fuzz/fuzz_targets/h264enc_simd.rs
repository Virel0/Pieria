//! Runs pieria-h264enc's vector code and its twins in plain Rust on any samples and checks they
//! agree, bit for bit: the sums of samples and of their squares, those of absolute, of squared and
//! of transformed differences of every size of block, the samples at half places around one, both
//! forward transforms, the 8x8 inverse one, the levels of any coefficients, and the deblocking
//! filter on an edge.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_h264enc::twins::{self, Set};

/// What `of` gives, which must be the same with every instruction set.
fn same<T: PartialEq + std::fmt::Debug>(of: impl Fn(Set) -> T) {
    let all: Vec<T> = twins::sets().into_iter().map(of).collect();
    assert!(all.windows(2).all(|w| w[0] == w[1]), "{all:?}");
}

/// The measures of two blocks.
fn measures<const W: usize, const H: usize>(how: u8, mut sample: impl FnMut() -> u8) {
    let [a, b]: [[[u8; W]; H]; 2] = [(); 2].map(|_| [(); H].map(|_| [(); W].map(|_| sample())));
    same(|at| twins::sad(at, &a, &b));
    same(|at| twins::squares(at, &a, &b));
    same(|at| twins::satd(at, &a, &b));
    same(|at| twins::satd_8x8(at, &a, &b));
    let lines = [(); H].map(|_| [(); 32].map(|_| sample()));
    let (x, limit) = (usize::from(how % 40), 256 * u32::from(sample()));
    same(|at| twins::sad_within(at, &a, &lines, x, limit));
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
    match what % 10 {
        0 => {
            let y = [(); 16].map(|_| [(); 16].map(|_| sample()));
            same(|at| twins::sums(at, &y));
            measures::<16, 16>(how, sample);
        }
        1 => measures::<16, 8>(how, sample),
        2 => measures::<8, 16>(how, sample),
        3 => {
            let a = [(); 8].map(|_| [(); 8].map(|_| sample()));
            let plane = [(); 24 * 9].map(|_| sample());
            same(|at| twins::sad_plane(at, &a, &plane, how.into()));
            measures::<8, 8>(how, sample);
        }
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
        7 => {
            // Neighbours are near each other often enough only if made so.
            let near = [255, 7, 31][usize::from(how % 3)];
            let from = sample();
            let y = [(); 8].map(|_| [(); 16].map(|_| from.wrapping_add(sample() & near)));
            let strong = how & 128 != 0;
            // tC0 goes up to 25, and is 0 or more on all lines of a strong edge.
            let tc0 = [(); 16].map(|_| (sample() % 27) as i8 - 1);
            let tc0 = tc0.map(|v| if strong { 0 } else { v });
            let by = [sample(), sample() % 19];
            same(|at| twins::deblock_luma(at, &y, (by, tc0, strong)));
            same(|at| twins::deblock_chroma(at, &y.as_chunks().0[0], (by, tc0, strong)));
        }
        8 => {
            // Coefficients whose sums keep to 16 bits, however they add up.
            let mut left = 4 * 32_704;
            let d = std::array::from_fn(|p| {
                let quarters = ((2 + p / 8 % 2) * (2 + p % 2)) as i32;
                let v = i32::from(i16::from_le_bytes([sample(), sample()])) >> (how % 14);
                let v = v.clamp(-left / quarters, left / quarters);
                left -= v.abs() * quarters;
                v
            });
            let prediction = [(); 8].map(|_| [(); 8].map(|_| sample()));
            same(|at| twins::add_8x8(at, &d, &prediction));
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
