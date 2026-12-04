//! Splits any bytes into NAL units and reads each as an H.264 and an HEVC sequence parameter
//! set: nothing panics, and a parameter set that reads describes a picture with some size.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_headers::{h264, hevc, nal};

fuzz_target!(|data: &[u8]| {
    let _ = nal::rbsp(data);
    for unit in nal::annex_b(data).into_iter().chain([data]) {
        if let Ok(sps) = h264::parse_sps(unit) {
            assert!(sps.width > 0 && sps.height > 0);
        }
        if let Ok(sps) = hevc::parse_sps(unit) {
            assert!(sps.width > 0 && sps.height > 0);
        }
    }
});
