//! Runs pieria-hevcenc's vector code and its twins in plain Rust on any bytes and checks they
//! agree, bit for bit: the Hadamard sum of 8x8 differences of samples, the sum of absolute
//! differences of two lines of any length, and the forward transform along the lines of blocks
//! of 4 to 32 at any rounding.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_hevcenc::kernels::{self, Set};

/// What `of` gives, which must be the same with every instruction set.
fn same<T: PartialEq + std::fmt::Debug>(of: impl Fn(Set) -> T) {
    let all: Vec<T> = kernels::sets().into_iter().map(of).collect();
    assert!(all.windows(2).all(|w| w[0] == w[1]), "{all:?}");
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
    match what % 3 {
        0 => {
            // Differences of samples of 8 bits, as the kernel is for.
            let block = [(); 8].map(|_| [(); 8].map(|_| i16::from(sample()) - i16::from(sample())));
            same(|at| kernels::hadamard(at, &block));
        }
        1 => {
            let a: Vec<u8> = (0..how).map(|_| sample()).collect();
            let b: Vec<u8> = (0..how.rotate_left(3)).map(|_| sample()).collect();
            same(|at| kernels::apart(at, &a, &b));
        }
        _ => {
            let n = 4usize << (how & 3);
            let shift = 1 + u32::from(how >> 2 & 15);
            let number = |s: &mut dyn FnMut() -> u8| i16::from_le_bytes([s(), s()]);
            let from: Vec<i16> = (0..n * n).map(|_| number(&mut sample)).collect();
            same(|at| {
                let mut to = vec![0; n * n];
                kernels::along(at, n, shift, &from, &mut to);
                to
            });
        }
    }
});
