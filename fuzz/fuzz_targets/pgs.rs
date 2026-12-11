//! Decodes any bytes as a PGS track: the first byte picks a packet duration, and the rest is
//! cut into packets by a 16-bit length before each. Every picture is drawn on its frame and
//! written as PNG: nothing panics, every rectangle holds its width × height pixels and at most
//! 256 colours, limits hold even for objects and frames the data makes large, one picture's
//! rectangles together take no more than one allocation may, and neither does the work of one
//! display set (objects sent or placed again and again must not multiply it). Each picture is
//! also fitted to video of its own size and of a size the first byte picks, as burning it in
//! does: every rectangle placed lies inside the video, holds its pixels, and has no colour past
//! its alpha, and all of them take no more than one allocation.

#![no_main]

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
        let decoded = pgs.decode(&Packet {
            pts_ns,
            duration_ns,
            data: packet,
        });
        assert!(pgs.peak_work() <= LIMITS.max_allocation, "a display set's work past the limits");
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
            let other = [u32::from(choice) * 13 + 1, u32::from(choice >> 2) * 7 + 1];
            for [width, height] in [[picture.width, picture.height], other] {
                let Ok(placed) = picture.fitted(width, height, &LIMITS) else {
                    continue;
                };
                let mut bytes = 0_u64;
                for p in &placed {
                    assert!(u64::from(p.x) + u64::from(p.width) <= u64::from(width));
                    assert!(u64::from(p.y) + u64::from(p.height) <= u64::from(height));
                    assert_eq!(p.rgba.len() as u64, u64::from(p.width) * u64::from(p.height) * 4);
                    assert!(p.rgba.chunks(4).all(|c| c[0] <= c[3] && c[1] <= c[3] && c[2] <= c[3]));
                    bytes += p.rgba.len() as u64;
                }
                assert!(bytes <= LIMITS.max_allocation, "fitted pictures past the limits");
            }
        }
    }
});
