//! Reads any bytes as an MPEG transport stream, then every stream's random access points:
//! nothing panics, packets are 188 or 192 bytes, and every access point lies on a packet
//! boundary inside the data.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_ts::{random_access_points, read};

fuzz_target!(|data: &[u8]| {
    let limits = Limits::default();
    let Ok(ts) = read(data, &limits) else {
        return;
    };
    assert!(ts.packet_size == 188 || ts.packet_size == 192);
    for stream in ts.programs.iter().flat_map(|p| &p.streams) {
        if let Ok(points) = random_access_points(data, &ts, stream.pid, &limits) {
            for point in points {
                assert!(point.offset % ts.packet_size == 0);
                assert!(point.offset < data.len() as u64);
            }
        }
    }
});
