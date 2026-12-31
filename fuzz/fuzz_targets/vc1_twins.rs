//! Runs the vector kernels of `pieria-vc1` beside their twins in plain Rust on any bytes and checks
//! they agree: both interpolations at every part of a sample, averages and copies, the inverse
//! transforms with any coefficients, residue put and added, and the loop filter along level and
//! upright edges at any quantizer.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_vc1::twins::{self, Plane, SIDE};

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
    let mut words = rest.as_chunks().0.iter().map(|&w| i16::from_le_bytes(w));
    let block = [0; 64].map(|_: i16| words.next().unwrap_or(0));
    match kind % 4 {
        0 => {
            let (from, to) = ([plane(), plane()], [plane(), plane()]);
            let size = [b & 1 != 0, b & 2 != 0];
            let [vector, twin] = twins::predict(kind >> 2, &from, &to, a, size);
            assert_eq!(vector, twin);
        }
        1 => {
            let [vector, twin] = twins::inverse(&block, a);
            assert_eq!(vector, twin);
        }
        2 => {
            let bias = [None, Some(0), Some(128)][usize::from(a % 3)];
            let [vector, twin] = twins::residue(&plane(), &block, bias);
            assert_eq!(vector, twin);
        }
        _ => {
            let masks = [b, b >> 2, b >> 4];
            let [vector, twin] = twins::edges(&plane(), kind >> 2, a, masks);
            assert_eq!(vector, twin);
        }
    }
});
