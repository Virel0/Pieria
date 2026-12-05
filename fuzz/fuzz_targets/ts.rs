//! Reads any bytes as an MPEG transport stream, then every stream's random access points and
//! first payloads: nothing panics, packets are 188 or 192 bytes, every access point lies on a
//! packet boundary inside the data, and payloads come from listed streams, in file order.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_ts::{first_payloads, random_access_points, read};

fuzz_target!(|data: &[u8]| {
    let limits = Limits::default();
    let Ok(ts) = read(data, &limits) else {
        return;
    };
    assert!(ts.packet_size == 188 || ts.packet_size == 192);
    if let Ok(payloads) = first_payloads(data, &ts, 2, &limits) {
        let pids: Vec<u16> = ts
            .programs
            .iter()
            .flat_map(|p| &p.streams)
            .map(|s| s.pid)
            .collect();
        assert!(payloads.iter().all(|p| pids.contains(&p.pid)));
        assert!(payloads.windows(2).all(|w| w[0].offset <= w[1].offset));
    }
    for stream in ts.programs.iter().flat_map(|p| &p.streams) {
        if let Ok(points) = random_access_points(data, &ts, stream.pid, &limits) {
            for point in points {
                assert!(point.offset % ts.packet_size == 0);
                assert!(point.offset < data.len() as u64);
            }
        }
    }
});
