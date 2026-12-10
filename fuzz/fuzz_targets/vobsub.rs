//! Decodes any bytes as a VobSub track: the first byte picks a Matroska track (whose
//! CodecPrivate, the `.idx` settings, is the first piece) or an MP4 one (whose decoder
//! configuration it is), and the rest is cut into packets by a 16-bit length before each.
//! Every picture is drawn on its frame and written as PNG: nothing panics, every rectangle
//! holds its width × height pixels and four colours, pictures end no earlier than they
//! start, a picture's rectangles take no more than one allocation may, and no packet takes more
//! than a second to decode.

#![no_main]

use std::time::{Duration, Instant};

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_subs::{Packet, VobSub, png};

/// Small limits, so large areas and frames are refused quickly rather than allocated.
const LIMITS: Limits = Limits {
    max_allocation: 256 << 10,
    max_elements: 1 << 16,
    max_depth: 32,
};

/// The next piece of `rest`, after its 16-bit length.
fn piece<'a>(rest: &mut &'a [u8]) -> Option<&'a [u8]> {
    let ([l0, l1], after) = rest.split_first_chunk::<2>()?;
    let length = usize::from(u16::from_be_bytes([*l0, *l1])).min(after.len());
    let (piece, after) = after.split_at(length);
    *rest = after;
    Some(piece)
}

fuzz_target!(|data: &[u8]| {
    let Some((&choice, mut rest)) = data.split_first() else {
        return;
    };
    let setup = piece(&mut rest).unwrap_or_default();
    let mut decoder = if choice & 1 == 0 {
        VobSub::from_idx(setup, LIMITS)
    } else {
        VobSub::from_mp4(setup, u32::from(choice), 64, LIMITS)
    };
    let mut pts_ns = 0_i64;
    while let Some(packet) = piece(&mut rest) {
        pts_ns += 40_000_000;
        let duration_ns = (choice & 2 == 2).then_some(i64::from(choice) * 1_000_000);
        let started = Instant::now();
        let decoded = decoder.decode(&Packet {
            pts_ns,
            duration_ns,
            data: packet,
        });
        assert!(started.elapsed() < Duration::from_secs(1), "a packet took over a second");
        let Ok(pictures) = decoded else {
            continue;
        };
        for picture in pictures {
            assert!(picture.end_ns.is_none_or(|end| end >= picture.start_ns));
            let mut bytes = 0_u64;
            for rect in &picture.rects {
                assert_eq!(rect.pixels.len() as u64, u64::from(rect.width) * u64::from(rect.height));
                assert_eq!(rect.palette.len(), 4);
                bytes += rect.pixels.len() as u64 + 16;
            }
            assert!(bytes <= LIMITS.max_allocation, "a picture past the limits");
            if let Ok(frame) = picture.frame(&LIMITS) {
                let _ = png(picture.width, picture.height, &frame, &LIMITS);
            }
        }
    }
});
