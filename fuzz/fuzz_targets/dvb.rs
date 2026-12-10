//! Decodes any bytes as a DVB subtitle track: the first byte picks whether the decoder reads
//! every page or only page 1, and the rest is cut into packets by a 16-bit length before each.
//! Every picture is drawn on its frame and written as PNG: nothing panics, every rectangle holds
//! its width × height pixels and at most 256 colours, limits hold even for regions and frames
//! the data makes large, one picture's rectangles together take no more than one allocation
//! may, and no packet takes more than a second to decode (repeated regions and placements must
//! not multiply the work).

#![no_main]

use std::time::{Duration, Instant};

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_subs::{Dvb, Packet, png};

/// Small limits, so large regions and frames (720 × 576 RGBA, the default display, among them)
/// are refused quickly rather than allocated, and many inputs run each second.
const LIMITS: Limits = Limits {
    max_allocation: 256 << 10,
    max_elements: 1 << 16,
    max_depth: 32,
};

fuzz_target!(|data: &[u8]| {
    let Some((&choice, mut rest)) = data.split_first() else {
        return;
    };
    let pages = (choice & 1 == 1).then_some((1, 1));
    let mut dvb = Dvb::new(pages, LIMITS);
    let mut pts_ns = 0_i64;
    while let Some(([l0, l1], after)) = rest.split_first_chunk::<2>() {
        let length = usize::from(u16::from_be_bytes([*l0, *l1])).min(after.len());
        let (packet, after) = after.split_at(length);
        rest = after;
        pts_ns += 40_000_000;
        let started = Instant::now();
        let decoded = dvb.decode(&Packet {
            pts_ns,
            duration_ns: None,
            data: packet,
        });
        assert!(started.elapsed() < Duration::from_secs(1), "a packet took over a second");
        let Ok(pictures) = decoded else {
            continue;
        };
        for picture in pictures {
            assert!(picture.start_ns <= pts_ns);
            let mut bytes = 0_u64;
            for rect in &picture.rects {
                assert_eq!(rect.pixels.len() as u64, u64::from(rect.width) * u64::from(rect.height));
                assert!(rect.palette.len() <= 256);
                bytes += rect.pixels.len() as u64 + rect.palette.len() as u64 * 4;
            }
            assert!(bytes <= LIMITS.max_allocation, "a picture past the limits");
            if let Ok(frame) = picture.frame(&LIMITS) {
                let _ = png(picture.width, picture.height, &frame, &LIMITS);
            }
        }
    }
});
