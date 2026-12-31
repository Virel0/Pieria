//! Which VC-1 frames a window leaves out, on streams `pieria-vc1`'s tests wrote.

use std::ops::ControlFlow;

use super::*;
use crate::gpu_decode::container::tests::crc32;
use crate::stills::reading::open_video;
use crate::testing::{Saved, crates, saved, video_matroska};

/// The streams' pictures come out in this order: I, B, B, P, B, P, BI, P, I, B, P, as coded I,
/// P, B, B, P, B, P, BI, I, P, B.
const SHOWN: [i64; 11] = [0, 3, 1, 2, 5, 4, 7, 6, 8, 10, 9];

/// A `BITMAPINFOHEADER` for `fourcc` with setup data after it.
fn bitmap(fourcc: &[u8; 4], [width, height]: [u32; 2], setup: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for word in [40 + setup.len() as u32, width, height, 0x0018_0001] {
        out.extend(word.to_le_bytes());
    }
    out.extend(fourcc);
    out.extend([0; 20]);
    out.extend(setup);
    out
}

/// The written stream `name` in a Matroska file, a picture every 40 ms at the `places` given.
fn file(name: &str, places: [i64; 11]) -> Saved {
    let data = std::fs::read(crates().join("pieria-vc1/tests/files").join(name)).unwrap();
    let (private, size, frames) = if name.ends_with(".rcv") {
        // Annex L: the sequence layer, then each frame after its length and time.
        let word = |at: usize| u32::from_le_bytes(data[at..at + 4].try_into().unwrap());
        let size = [word(16), word(12)];
        let (mut frames, mut at) = (Vec::new(), 36);
        while at < data.len() {
            let len = word(at) as usize & 0xFF_FFFF;
            frames.push(data[at + 8..at + 8 + len].to_vec());
            at += 8 + len;
        }
        (bitmap(b"WMV3", size, &data[8..12]), size, frames)
    } else {
        let (mut setup, mut frames) = (Vec::new(), Vec::<Vec<u8>>::new());
        for unit in annex_b(&data) {
            let whole = [&[0, 0, 1], unit].concat();
            match (unit[0], frames.last_mut()) {
                (0x0D, _) => frames.push(whole),
                (_, Some(frame)) => frame.extend(whole),
                (_, None) => setup.extend(whole),
            }
        }
        let size = [96, 64];
        (bitmap(b"WVC1", size, &setup), size, frames)
    };
    assert_eq!(frames.len(), SHOWN.len(), "{name}");
    let frames = frames.into_iter().zip(places).enumerate();
    let frames = frames.map(|(n, (data, at))| (at * 40, n == 0, data));
    let codec = ("V_MS/VFW/FOURCC", &private[..]);
    let mkv = video_matroska(codec, size.map(u64::from), frames.collect());
    saved(&format!("{name}.mkv"), &mkv)
}

/// The pictures shown of `name`, those `wanted` or all: each one's place and its samples'
/// checksum.
fn shown(name: &std::ffi::OsString, wanted: Option<&[i64]>, threads: usize) -> Vec<(i64, u32)> {
    let limits = Limits::default();
    let opened = open_video(name, None, &limits).unwrap();
    let plan = Plan::Window {
        from_ns: opened.start_ns,
        until_ns: opened.start_ns + 60_000_000_000,
    };
    let start = opened.start_ns;
    let place = move |t: i64| (t - start) / 40_000_000;
    let wanted = wanted.map(<[i64]>::to_vec);
    let want: Want = Rc::new(move |t, _| wanted.as_ref().is_none_or(|w| w.contains(&place(t))));
    let mut got = Vec::new();
    let mut each = |s: Shown<'_>| {
        let View::Gpu(f) = s.view else {
            panic!("not a frame of samples")
        };
        got.push((place(s.pts_ns), crc32(f.data)));
        Ok(())
    };
    let api = (Api::Cpu, Some(Threads::new(threads)));
    decode(&opened, plan, api, &limits, &want, &mut each).unwrap();
    got
}

#[test]
fn leaves_out_b_pictures_with_the_others_the_same() {
    let limits = Limits::default();
    // Every B picture, and in the Advanced profile the BI picture.
    for (name, left_out) in [
        ("advanced-all.vc1", &[2, 3, 5, 7, 10][..]),
        ("interlaced-all.vc1", &[2, 3, 5, 7, 10]),
        ("main-all.rcv", &[2, 3, 5, 10]),
    ] {
        let mkv = file(name, SHOWN);
        let opened = open_video(&mkv, None, &limits).unwrap();
        let (skipping, mut may) = (Skipping::new(&limits), Vec::new());
        opened
            .each_frame(None, &limits, &mut |f| {
                may.push(skipping.may_leave_out(&opened, &f.data));
                Ok(ControlFlow::Continue(()))
            })
            .unwrap();
        let places: Vec<usize> = (0..may.len()).filter(|&n| may[n]).collect();
        assert_eq!(places, left_out, "{name}");
        // The same where the file has its frames' times in decoding order.
        let decoding = file(name, std::array::from_fn(|n| n as i64));
        let pictures = shown(&mkv, None, 1);
        assert_eq!(pictures.len(), SHOWN.len(), "{name}");
        for (mkv, threads) in [(&mkv, 1), (&mkv, 3), (&decoding, 1), (&decoding, 3)] {
            assert_eq!(shown(mkv, None, threads), pictures, "{name}");
            for wanted in [&[0, 10][..], &[2, 7], &[4, 6, 9]] {
                let of = |p: &&(i64, u32)| wanted.contains(&p.0);
                let want: Vec<_> = pictures.iter().filter(of).copied().collect();
                let got = shown(mkv, Some(wanted), threads);
                assert_eq!(got, want, "{name}: {wanted:?} on {threads} threads");
            }
        }
    }
}
