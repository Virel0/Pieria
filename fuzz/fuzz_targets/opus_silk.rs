//! Decodes any bytes as SILK packets: the first byte picks the internal rate, the packet length
//! and the coded channels, the rest is split into packets at each 0xfe byte, an empty one
//! concealed, so the state kept between frames (filters, pitch, stereo, resampler) is reached
//! too. Nothing panics and every call gives the samples it says.

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Some((&setup, rest)) = data.split_first() else {
        return;
    };
    let fs_khz = [8, 12, 16][usize::from(setup & 3) % 3];
    let ms = [10, 20, 40, 60][usize::from(setup >> 2 & 3)];
    let stream = 1 + usize::from(setup >> 4 & 1);
    let frames: Vec<&[u8]> = rest.split(|&b| b == 0xfe).take(16).collect();
    pieria_opus::fuzzing::silk(&frames, fs_khz, ms, stream);
});
