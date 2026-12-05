//! Reads any bytes as H.264, HEVC and AV1 configuration records and as Dolby Vision's record and
//! descriptor, splits them into NAL units read as H.264 and HEVC sequence parameter sets, and
//! into OBUs whose sequence headers are read: nothing panics, a record that reads has 1 to 4 byte
//! length prefixes, and a header that reads describes a picture with some size.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_headers::{av1, config, dolby_vision, h264, hevc, nal};

fuzz_target!(|data: &[u8]| {
    if let Ok(c) = config::parse_avc_config(data) {
        assert!((1..=4).contains(&c.nal_length_size));
    }
    if let Ok(c) = config::parse_hevc_config(data) {
        assert!((1..=4).contains(&c.nal_length_size));
    }
    if let Ok(c) = av1::parse_av1_config(data) {
        let _ = av1::find_sequence_header(&c.config_obus);
    }
    let _ = dolby_vision::parse_config(data);
    let _ = dolby_vision::parse_ts_descriptor(data);
    if let Ok(obus) = av1::obus(data) {
        for obu in obus {
            if let Ok(s) = av1::parse_sequence_header(obu.payload) {
                assert!(s.width > 0 && s.height > 0);
                assert!([8, 10, 12].contains(&s.bit_depth));
            }
        }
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
