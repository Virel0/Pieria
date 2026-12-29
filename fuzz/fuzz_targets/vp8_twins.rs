//! Runs the vector kernels of `pieria-vp8` beside their twins in plain Rust on any bytes and checks
//! they agree: interpolation at every part of a sample and block size, the inverse transform with any
//! coefficients, and both loop filters along level and upright edges at any strength.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_vp8::twins::{self, Plane, SIDE};

fuzz_target!(|data: &[u8]| {
    let Some((&[kind, a, b, c], rest)) = data.split_first_chunk::<4>() else {
        return;
    };
    // Samples near one another where `c` says so, so that edges are filtered too.
    let near = |s: u8| if c & 1 == 0 { s } else { 100 + s % 16 };
    let mut bytes = rest.iter().copied().chain(std::iter::repeat(c));
    let mut plane = || -> Plane {
        let mut plane = [0; SIDE * SIDE];
        plane.iter_mut().zip(&mut bytes).for_each(|(to, s)| *to = near(s));
        plane
    };
    match kind % 3 {
        0 => {
            let size = [[4, 4], [8, 8], [16, 16], [8, 4], [16, 8]][usize::from(b % 5)];
            let planes = [plane(), plane()];
            let [vector, twin] = twins::interpolate(&planes, kind & 64 != 0, [a, a >> 3], size);
            assert_eq!(vector, twin);
        }
        1 => {
            let mut words = rest.as_chunks().0.iter().map(|&w| i16::from_le_bytes(w));
            let mut block = || [0; 16].map(|_: i16| words.next().unwrap_or(0));
            let blocks = [block(), block()];
            let [vector, twin] = twins::add(&plane(), &blocks, a);
            assert_eq!(vector, twin);
        }
        _ => {
            let planes = [plane(), plane()];
            // As large as the largest level and the softest filter make them.
            let limits = [b % 194, c >> 1 & 63, c >> 6];
            let [vector, twin] = twins::edge(&planes, a, kind & 64 != 0, limits);
            assert_eq!(vector, twin);
        }
    }
});
