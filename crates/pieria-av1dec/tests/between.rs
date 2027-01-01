//! The decoder against `pieria-av1enc`'s groups of pictures coded out of order: hidden frames,
//! frames shown later, blocks predicted from two frames and in skip mode. Every picture shown
//! is the encoder's reconstruction, sample for sample, in the order the pictures went in, at
//! both bit depths, with a bit rate to meet, with key pictures asked for in the middle of a
//! group, and the bytes are the same on any number of threads.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use pieria_av1dec::{Decoder, Frame};
use pieria_av1enc::{Encoded, Gop, Picture, Preset, Rate, Settings, Tiling, Tools};
use pieria_core::{Limits, Threads};

/// A picture of `w` by `h` samples of `depth` bits that moves from frame to frame: smooth
/// waves sliding two samples a frame, a slower pattern under them, and a very little noise,
/// so that a picture is predicted well from one two or four before it and groups form.
fn plane(w: usize, h: usize, depth: u8, frame: usize, seed: u32) -> Vec<u16> {
    let max = (1u32 << depth) - 1;
    let mut state = (seed + 31 * frame as u32).wrapping_mul(2_654_435_761) | 1;
    let wave = |v: usize| {
        let v = (v % 256) as u32;
        if v < 128 { v } else { 255 - v }
    };
    (0..w * h)
        .map(|i| {
            let (x, y) = (i % w, i / w);
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let noise = state >> 31;
            let a = wave((x + 2 * frame) * 5 + y * 3 + seed as usize * 40);
            let b = wave((y + frame) * 7 + x * 2) / 4;
            ((a + b + 20 + noise) * max / 255).min(max) as u16
        })
        .collect()
}

/// The frames a decoder shows of `units`, as planes of 16-bit samples.
fn decode(units: &[Encoded]) -> Vec<[Vec<u16>; 3]> {
    let mut decoder = Decoder::new(&Limits::default());
    let mut frames = Vec::new();
    let mut sink = |f: &Frame<'_>| {
        let (w, h) = (f.size[0] as usize, f.size[1] as usize);
        let bytes = if f.bit_depth > 8 { 2 } else { 1 };
        let sample = |s: &[u8]| {
            if bytes == 1 {
                u16::from(s[0])
            } else {
                u16::from_le_bytes([s[0], s[1]]) >> (16 - f.bit_depth)
            }
        };
        let all: Vec<u16> = f.data.chunks_exact(bytes).map(sample).collect();
        let (luma, chroma) = all.split_at(w * h);
        let u = chroma.iter().step_by(2).copied().collect();
        let v = chroma.iter().skip(1).step_by(2).copied().collect();
        frames.push([luma.to_vec(), u, v]);
        Ok(())
    };
    for unit in units {
        decoder.push(&unit.data, &mut sink).unwrap();
    }
    decoder.finish(&mut sink).unwrap();
    assert_eq!((decoder.units_dropped(), decoder.frames_skipped()), (0, 0));
    frames
}

/// What a run codes: the pictures' size and depth, the quantizer and rate, the threads, and
/// the most pictures a group holds.
type Run = ((usize, usize), u8, (u8, Rate), usize, u32);

/// `frames` pictures coded as `run` says, a key frame every 13 (every 48 for 60 pictures or
/// more) and at each of `keys`, checked against the decoder.
fn check(run: Run, frames: usize, keys: &[usize]) -> Vec<Encoded> {
    check_of(run, frames, keys, |frame| frame)
}

/// [`check`] for pictures that show the moments `moment` gives.
fn check_of(
    run: Run,
    frames: usize,
    keys: &[usize],
    moment: impl Fn(usize) -> usize,
) -> Vec<Encoded> {
    let ((w, h), depth, (quantizer, rate), threads, between) = run;
    let settings = Settings {
        width: w as u32,
        height: h as u32,
        bit_depth: depth,
        quantizer,
    };
    let tiling = Tiling {
        carry_cdfs: true,
        ..Tiling::default()
    };
    // Groups grow from one picture to the next, so the largest need a long interval.
    let interval = if frames < 60 { 13 } else { 48 };
    let mut gop = Gop::tiled(settings, interval, &tiling, &Limits::default())
        .unwrap()
        .with_preset(Preset::LIVE)
        .with_tools(Tools {
            restoration: false,
            ..Tools::ALL
        })
        .with_threads(Threads::new(threads))
        .with_rate(rate)
        .unwrap()
        .with_between(between)
        .with_reconstruction();
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    let mut units = Vec::new();
    for frame in 0..frames {
        let now = moment(frame);
        let y = plane(w, h, depth, now, 1);
        let u = plane(cw, ch, depth, now / 2, 2);
        let v = plane(cw, ch, depth, now / 2, 3);
        let picture = Picture {
            y: &y,
            u: &u,
            v: &v,
        };
        if keys.contains(&frame) {
            gop.start_group();
        }
        units.extend(gop.push(&picture).unwrap());
    }
    units.extend(gop.flush().unwrap());
    assert_eq!(units.len(), frames, "a unit for every picture");
    let shown = decode(&units);
    assert_eq!(shown.len(), frames);
    for (n, (frame, unit)) in shown.iter().zip(&units).enumerate() {
        for (p, (got, want)) in frame.iter().zip(&unit.reconstruction).enumerate() {
            assert_eq!(got.len(), want.len(), "frame {n} plane {p}");
            let at = got.iter().zip(want).position(|(a, b)| a != b);
            assert!(at.is_none(), "{run:?}: frame {n} plane {p} at {at:?}");
        }
    }
    units
}

const QUALITY: Rate = Rate::ConstantQuality;

#[test]
fn groups_decode_to_the_encoders_reconstruction_in_the_order_shown() {
    for between in [2, 4, 8] {
        for (size, depth) in [((200, 136), 8), ((130, 70), 10)] {
            for quantizer in [40, 110, 190] {
                let units = check((size, depth, (quantizer, QUALITY), 1, between), 30, &[]);
                // Some units only show a frame coded before, in a few bytes; at coarser
                // quantizers pictures may be predicted too badly for groups.
                let shows = units.iter().filter(|unit| unit.data.len() < 40).count();
                assert!(
                    shows >= 8 || quantizer > 40,
                    "{size:?} at {quantizer}: {shows} frames shown later"
                );
            }
        }
    }
}

/// How many frame OBUs `unit` holds.
fn frames_in(unit: &Encoded) -> usize {
    let (mut at, mut frames) = (0, 0);
    while at < unit.data.len() {
        let kind = (unit.data[at] >> 3) & 15;
        let (mut size, mut shift) = (0usize, 0);
        at += 1;
        loop {
            let byte = unit.data[at];
            at += 1;
            size |= usize::from(byte & 127) << shift;
            shift += 7;
            if byte & 128 == 0 {
                break;
            }
        }
        frames += usize::from(kind == 6);
        at += size;
    }
    frames
}

#[test]
fn pictures_that_hardly_change_fill_groups_of_four_and_eight() {
    // A group's first unit holds its last frame, those between that others predict from,
    // and the first picture's own: three frames in a group of 4, four in one of 8.
    for (between, depth) in [(4, 8), (8, 8), (8, 10)] {
        let units = check(((200, 136), depth, (20, QUALITY), 2, between), 60, &[]);
        let most = units.iter().map(frames_in).max().unwrap();
        assert_eq!(
            most,
            if between == 4 { 3 } else { 4 },
            "groups of {between}"
        );
    }
}

#[test]
fn the_reconstruction_shown_is_near_the_picture() {
    // A unit's reconstruction is its own picture's: far from the one before or after.
    let (w, h) = (200, 136);
    let units = check(((w, h), 8, (60, QUALITY), 2, 4), 20, &[]);
    for (frame, unit) in units.iter().enumerate() {
        let error = |of: usize| -> u64 {
            let y = plane(w, h, 8, of, 1);
            let [luma, ..] = &unit.reconstruction;
            let pairs = luma.iter().zip(&y);
            pairs.map(|(&a, &b)| u64::from(a.abs_diff(b))).sum()
        };
        let own = error(frame);
        assert!(
            own < error(frame + 1) && (frame == 0 || own < error(frame - 1)),
            "frame {frame}"
        );
    }
}

#[test]
fn pictures_stay_in_order_where_groups_shrink_to_one_and_grow_again() {
    // Pictures that leap from one to the next end up in groups of their own, whose units
    // must wait for those of the groups before them, still in other threads' hands.
    let (w, h) = (264, 200);
    let moment = |frame: usize| match frame / 6 % 2 {
        0 => 1000 * (frame / 6) + frame,
        _ => 1000 * (frame / 6) + 37 * frame,
    };
    for threads in [1, 4] {
        let run = ((w, h), 8, (60, QUALITY), threads, 2);
        let units = check_of(run, 60, &[], moment);
        assert!(units.iter().any(|unit| frames_in(unit) == 2), "no group");
        let alone = units
            .windows(2)
            .filter(|two| two.iter().all(|unit| frames_in(unit) == 1));
        assert!(alone.count() > 4, "no pictures alone");
        for (frame, unit) in units.iter().enumerate() {
            let error = |of: usize| -> u64 {
                let y = plane(w, h, 8, moment(of), 1);
                let [luma, ..] = &unit.reconstruction;
                let pairs = luma.iter().zip(&y);
                pairs.map(|(&a, &b)| u64::from(a.abs_diff(b))).sum()
            };
            let own = error(frame);
            let near = (frame.saturating_sub(3)..frame + 4).filter(|&of| of != frame);
            assert!(
                near.min_by_key(|&of| error(of))
                    .is_none_or(|of| own < error(of))
            );
        }
    }
}

#[test]
fn groups_code_the_same_bytes_on_any_number_of_threads() {
    let rate = Rate::TargetBitrate {
        bits_per_second: 300_000,
        frame_rate: (24, 1),
    };
    for (size, depth, between) in [((264, 200), 8, 2), ((200, 136), 10, 4), ((264, 200), 8, 8)] {
        for how in [(120, QUALITY), (120, rate)] {
            let one = check((size, depth, how, 1, between), 30, &[]);
            for threads in [2, 5] {
                let several = check((size, depth, how, threads, between), 30, &[]);
                assert!(one == several, "{size:?} on {threads} threads");
            }
        }
    }
}

#[test]
fn key_pictures_come_where_they_are_asked_for_and_the_last_group_is_flushed() {
    for between in [2, 4, 8] {
        for frames in [1, 2, 3, 6, 11, 29] {
            check(
                ((136, 72), 8, (110, QUALITY), 2, between),
                frames,
                &[5, 6, 17],
            );
        }
    }
}

#[test]
fn groups_sized_to_a_bit_rate_decode_and_come_near_it() {
    let rate = Rate::TargetBitrate {
        bits_per_second: 300_000,
        frame_rate: (24, 1),
    };
    for between in [2, 8] {
        let units = check(((264, 200), 8, (120, rate), 2, between), 72, &[]);
        let bits: usize = units.iter().map(|unit| unit.data.len() * 8).sum();
        // Three seconds at 300 kbit/s.
        assert!((600_000..1_200_000).contains(&bits), "{bits} bits");
    }
}

#[test]
fn a_sequence_with_groups_refuses_a_picture_outside_them() {
    let settings = Settings {
        width: 64,
        height: 64,
        bit_depth: 8,
        quantizer: 100,
    };
    let mut gop = Gop::new(settings, 10, &Limits::default())
        .unwrap()
        .with_preset(Preset::LIVE)
        .with_between(2);
    let (y, c) = (vec![90; 64 * 64], vec![128; 32 * 32]);
    let picture = Picture {
        y: &y,
        u: &c,
        v: &c,
    };
    assert!(gop.encode(&picture).is_err());
    assert_eq!(gop.push(&picture).unwrap().len(), 1);
}

#[test]
fn a_sequence_without_groups_pushes_what_it_encodes() {
    let run = ((200, 136), 8, (110, QUALITY), 2, 1);
    let pushed = check(run, 12, &[]);
    let settings = Settings {
        width: 200,
        height: 136,
        bit_depth: 8,
        quantizer: 110,
    };
    let tiling = Tiling {
        carry_cdfs: true,
        ..Tiling::default()
    };
    let mut gop = Gop::tiled(settings, 13, &tiling, &Limits::default())
        .unwrap()
        .with_preset(Preset::LIVE)
        .with_tools(Tools {
            restoration: false,
            ..Tools::ALL
        })
        .with_threads(Threads::new(2))
        .with_reconstruction();
    for (frame, unit) in pushed.iter().enumerate() {
        let y = plane(200, 136, 8, frame, 1);
        let u = plane(100, 68, 8, frame / 2, 2);
        let v = plane(100, 68, 8, frame / 2, 3);
        let picture = Picture {
            y: &y,
            u: &u,
            v: &v,
        };
        assert!(gop.encode(&picture).unwrap() == *unit, "frame {frame}");
    }
}
