//! Reads any bytes as H.264 and HEVC configuration records, and splits them into NAL units read
//! as H.264 and HEVC sequence parameter sets: nothing panics, a record that reads has 1 to 4
//! byte length prefixes, and a parameter set that reads describes a picture with some size.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_headers::{config, h264, hevc, nal};

fuzz_target!(|data: &[u8]| {
    if let Ok(c) = config::parse_avc_config(data) {
        assert!((1..=4).contains(&c.nal_length_size));
    }
    if let Ok(c) = config::parse_hevc_config(data) {
        assert!((1..=4).contains(&c.nal_length_size));
    }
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
