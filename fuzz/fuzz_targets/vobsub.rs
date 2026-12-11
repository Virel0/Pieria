//! Decodes any bytes as a VobSub track: the first byte picks a Matroska track (whose
//! CodecPrivate, the `.idx` settings, is the first piece) or an MP4 one (whose decoder
//! configuration it is), and the rest is cut into packets by a 16-bit length before each.
//! Every picture is drawn on its frame and written as PNG: nothing panics, every rectangle
//! holds its width × height pixels and four colours, pictures end no earlier than they
//! start, and a picture's rectangles, and the pixels decoded for them, take no more than one
//! allocation may.
//! Each picture is also fitted to video of its own size and of a size the first byte picks,
//! as burning it in does (its frame may claim any size): every rectangle placed lies inside
//! the video, holds its pixels, and has no colour past its alpha, and all of them take no more
//! than one allocation.

#![no_main]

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
        let decoded = decoder.decode(&Packet {
            pts_ns,
            duration_ns,
            data: packet,
        });
        assert!(decoder.peak_work() <= LIMITS.max_allocation, "a unit's work past the limits");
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
