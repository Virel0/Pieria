//! Reads any bytes with pieria-opus's range decoder: the first half of the input chooses the
//! reads, the rest is the frame. Nothing panics, every value is within its range and the count
//! of bits used only grows.

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let (ops, frame) = data.split_at(data.len() / 2);
    pieria_opus::fuzzing::range(ops, frame);
});
