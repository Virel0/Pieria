//! Decodes any bytes as CELT frames: the first byte picks the frame size, the coded and output
//! channels and the last band, the rest is split into frames at each 0xfe byte, so the state
//! kept between frames (energies, overlap, post-filter) is reached too. Nothing panics and every
//! sample is finite.

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Some((&setup, rest)) = data.split_first() else {
        return;
    };
    let n = 120 << (setup & 3);
    let stream = 1 + usize::from(setup >> 2 & 1);
    let channels = 1 + usize::from(setup >> 3 & 1);
    let end = [13, 17, 19, 21][usize::from(setup >> 4 & 3)];
    let frames: Vec<&[u8]> = rest.split(|&b| b == 0xfe).take(16).collect();
    pieria_opus::fuzzing::celt(&frames, n, channels, stream, end);
});
