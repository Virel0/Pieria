//! Decodes any bytes as a PGS track: the first byte picks a packet duration, and the rest is
//! cut into packets by a 16-bit length before each. Every picture is drawn on its frame and
//! written as PNG: nothing panics, every rectangle holds its width × height pixels and at most
//! 256 colours, limits hold even for objects and frames the data makes large, one picture's
//! rectangles together take no more than one allocation may, and no packet takes more than a
//! second to decode (a placement repeated many times must not multiply the work).

#![no_main]

use std::time::{Duration, Instant};

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_subs::{Packet, Pgs, png};

/// Small limits, so large objects and frames are refused quickly rather than allocated.
const LIMITS: Limits = Limits {
    max_allocation: 4 << 20,
    max_elements: 1 << 16,
    max_depth: 32,
};

fuzz_target!(|data: &[u8]| {
    let Some((&choice, mut rest)) = data.split_first() else {
        return;
    };
    let mut pgs = Pgs::new(LIMITS);
    let mut pts_ns = 0_i64;
    while let Some(([l0, l1], after)) = rest.split_first_chunk::<2>() {
        let length = usize::from(u16::from_be_bytes([*l0, *l1])).min(after.len());
        let (packet, after) = after.split_at(length);
        rest = after;
        pts_ns += 40_000_000;
        let duration_ns = (choice & 1 == 1).then_some(i64::from(choice) * 1_000_000);
        let started = Instant::now();
        let decoded = pgs.decode(&Packet {
            pts_ns,
            duration_ns,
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
