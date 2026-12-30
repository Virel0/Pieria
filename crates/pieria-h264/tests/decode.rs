//! Decodes H.264 streams made by x264 and compares every frame put out with what ffmpeg's
//! decoder puts out for it, as CRC-32s of NV12 pictures in output order (`files/make.sh`, and
//! the GPU decoders' streams beside their crates), and checks what is refused.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::path::{Path, PathBuf};

use pieria_bits::crc32_ieee;
use pieria_core::{Error, Limits, Threads};
use pieria_h264::{DecodeError, Decoder, Frame, Stats};
use pieria_headers::nal::annex_b;

fn crates() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

/// Each frame's CRC-32 and size, and the stats.
type Decoded = (Vec<u32>, Vec<[u32; 2]>, Stats);

/// Decodes the Annex B stream at `path`.
fn decode(path: &Path) -> Result<Decoded, DecodeError> {
    let data = std::fs::read(path).unwrap();
    let mut d = Decoder::new(&Limits::default());
    let mut crcs = Vec::new();
    let mut sizes = Vec::new();
    let mut sink = |f: &Frame<'_>| {
        crcs.push(crc32_ieee(f.data));
        sizes.push(f.size);
        Ok(())
    };
    for nal in annex_b(&data) {
        d.push(nal, &mut sink)?;
    }
    d.finish(&mut sink)?;
    Ok((crcs, sizes, d.stats()))
}

/// The CRC-32s a `.crc` file beside a stream lists, one hex value a line.
fn expected(path: &Path) -> Vec<u32> {
    std::fs::read_to_string(path.with_extension("crc"))
        .unwrap()
        .lines()
        .map(|l| u32::from_str_radix(l.trim().trim_start_matches("0x"), 16).unwrap())
        .collect()
}

/// Checks that the stream at `path` decodes to ffmpeg's frames, the first `upto` of them if
/// given, cleanly.
fn matches(path: &Path, upto: Option<usize>) {
    let (crcs, _, stats) = decode(path).unwrap();
    let want = expected(path);
    let n = upto.unwrap_or(want.len());
    assert_eq!(crcs.len(), want.len(), "{}: frame count", path.display());
    assert_eq!(&crcs[..n], &want[..n], "{}: frames", path.display());
    if upto.is_none() {
        assert_eq!(stats.damaged_slices, 0, "{}", path.display());
        assert_eq!(stats.concealed_macroblocks, 0, "{}", path.display());
    }
}

#[test]
fn own_streams_match_ffmpeg() {
    for name in [
        "cavlc-intra-nodb",
        "cavlc-intra",
        "cavlc-main",
        "cavlc-high",
        "cabac-temporal",
        "cabac-weights",
        "cabac-idc1",
        "crop-122x92",
        "chroma-offsets",
    ] {
        matches(
            &crates().join(format!("pieria-h264/tests/files/{name}.h264")),
            None,
        );
    }
}

#[test]
fn gpu_streams_match_ffmpeg() {
    for path in [
        "pieria-gpu/tests/files/high-176x144.h264",
        "pieria-gpu/tests/files/pyramid-176x144.h264",
        "pieria-vaapi/tests/files/h264-cavlc-176x144.h264",
        "pieria-vaapi/tests/files/h264-cqm-176x144.h264",
        "pieria-vaapi/tests/files/h264-baseline-174x142.h264",
    ] {
        matches(&crates().join(path), None);
    }
}

#[test]
fn a_gap_matches_up_to_it() {
    // Pictures 4 to 6 were dropped: the pictures after the gap refer to frames H.264 leaves
    // undefined, so only those before it are compared. The rest decode, concealed as the GPU
    // path conceals them, with no slice damaged.
    let path = crates().join("pieria-vaapi/tests/files/h264-gaps-176x144.h264");
    matches(&path, Some(4));
    let (_, _, stats) = decode(&path).unwrap();
    assert_eq!(stats.damaged_slices, 0);
}

#[test]
fn cropping_gives_the_output_size() {
    let (_, sizes, _) = decode(&crates().join("pieria-h264/tests/files/crop-122x92.h264")).unwrap();
    assert!(sizes.iter().all(|&s| s == [122, 92]), "{sizes:?}");
}

/// Every frame of the stream at `path`, as NV12 or as planes.
fn frames(path: &Path, planar: bool) -> Vec<(Vec<u8>, [u32; 2])> {
    let data = std::fs::read(path).unwrap();
    let mut d = Decoder::new(&Limits::default());
    d.set_planar(planar);
    let mut got = Vec::new();
    let mut sink = |f: &Frame<'_>| {
        got.push((f.data.to_vec(), f.size));
        Ok(())
    };
    for nal in annex_b(&data) {
        d.push(nal, &mut sink).unwrap();
    }
    d.finish(&mut sink).unwrap();
    got
}

/// Every frame of the stream at `path` as [`Frame::write_planar`] writes it, left in place.
fn written(path: &Path) -> Vec<(Vec<u8>, [u32; 2])> {
    let data = std::fs::read(path).unwrap();
    let mut d = Decoder::new(&Limits::default());
    d.set_in_place(true);
    let mut got = Vec::new();
    let mut sink = |f: &Frame<'_>| {
        assert!(f.data.is_empty(), "the samples stay where they are");
        let mut out = Vec::new();
        f.write_planar(&mut out)?;
        got.push((out, f.size));
        Ok(())
    };
    for nal in annex_b(&data) {
        d.push(nal, &mut sink).unwrap();
    }
    d.finish(&mut sink).unwrap();
    got
}

#[test]
fn frames_written_in_place_are_the_planar_frames() {
    // Cropped frames; frames larger than the writer's piece, field pairs woven among them; and
    // samples of two bytes.
    for path in [
        "pieria-h264/tests/files/crop-122x92.h264",
        "pieria-vaapi/tests/files/h264-baseline-174x142.h264",
        "pieria-vaapi/tests/files/h264-gaps-176x144.h264",
        "pieria-h264/tests/files/deep/nine-cavlc.264",
    ] {
        let path = crates().join(path);
        assert_eq!(written(&path), frames(&path, true), "{path:?}");
    }
}

/// Every frame of the stream at `path`, left in place: its rows one after another, and all of it
/// as [`Frame::pack`] puts it.
fn by_rows(path: &Path) -> Vec<[Vec<u8>; 2]> {
    let data = std::fs::read(path).unwrap();
    let mut d = Decoder::new(&Limits::default());
    d.set_in_place(true);
    let mut got = Vec::new();
    let mut sink = |f: &Frame<'_>| {
        let [w, h] = f.size.map(|s| s as usize);
        let bytes = if f.bit_depth > 8 { 2 } else { 1 };
        let mut rows = Vec::new();
        for (chroma, wide, high) in [(false, w, h), (true, 2 * w.div_ceil(2), h.div_ceil(2))] {
            let mut row = vec![0; wide * bytes];
            for y in 0..high {
                f.row(chroma, y, &mut row);
                rows.extend_from_slice(&row);
            }
            row.fill(77);
            f.row(chroma, high, &mut row);
            assert!(row.iter().all(|&s| s == 77), "no row past the last");
        }
        let mut whole = vec![7; 3];
        f.pack(&mut whole);
        got.push([rows, whole]);
        Ok(())
    };
    for nal in annex_b(&data) {
        d.push(nal, &mut sink).unwrap();
    }
    d.finish(&mut sink).unwrap();
    got
}

#[test]
fn frames_read_by_rows_are_the_nv12_frames() {
    for path in [
        "pieria-h264/tests/files/crop-122x92.h264",
        "pieria-vaapi/tests/files/h264-baseline-174x142.h264",
        "pieria-vaapi/tests/files/h264-gaps-176x144.h264",
        "pieria-h264/tests/files/deep/nine-cavlc.264",
        "pieria-h264/tests/files/deep/ten-cavlc.264",
    ] {
        let path = crates().join(path);
        let whole = frames(&path, false)
            .into_iter()
            .map(|(f, _)| [f.clone(), f]);
        assert!(by_rows(&path) == whole.collect::<Vec<_>>(), "{path:?}");
    }
}

#[test]
fn a_writer_that_fails_ends_the_decoding() {
    struct Full(usize);
    impl std::io::Write for Full {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            if self.0 < buf.len() {
                return Err(std::io::ErrorKind::StorageFull.into());
            }
            self.0 -= buf.len();
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let data = std::fs::read(crates().join("pieria-h264/tests/files/crop-122x92.h264")).unwrap();
    let mut d = Decoder::new(&Limits::default());
    d.set_in_place(true);
    // Room for one frame and part of the next.
    let mut out = Full(122 * 92 * 2);
    let mut sink = |f: &Frame<'_>| f.write_planar(&mut out);
    let units = annex_b(&data);
    let failed = units.iter().find_map(|nal| d.push(nal, &mut sink).err());
    let e = failed.or_else(|| d.finish(&mut sink).err());
    assert_eq!(e, Some(DecodeError::Write(std::io::ErrorKind::StorageFull)));
    assert_eq!(d.stats().frames, 1);
}

#[test]
fn planar_frames_are_the_nv12_frames_apart() {
    // Cropped frames, one with chroma of odd size.
    for path in [
        "pieria-h264/tests/files/crop-122x92.h264",
        "pieria-vaapi/tests/files/h264-baseline-174x142.h264",
    ] {
        let path = crates().join(path);
        let (nv12, planar) = (frames(&path, false), frames(&path, true));
        assert_eq!(nv12.len(), planar.len());
        for ((n, size), (p, _)) in nv12.iter().zip(&planar) {
            let luma = (size[0] * size[1]) as usize;
            let (y, uv) = n.split_at(luma);
            let apart: Vec<u8> = [y, &uv.iter().step_by(2).copied().collect::<Vec<_>>()]
                .concat()
                .into_iter()
                .chain(uv.iter().skip(1).step_by(2).copied())
                .collect();
            assert_eq!(&apart, p, "{}", path.display());
        }
    }
}

/// What decoding `path` is refused for.
fn refusal(path: &Path) -> &'static str {
    match decode(path) {
        Err(DecodeError::Stream(Error::Unsupported { what, .. })) => what,
        other => panic!("{}: not refused: {other:?}", path.display()),
    }
}

#[test]
fn refuses_what_it_does_not_decode() {
    let cases = [
        (
            "pieria-headers/tests/files/h264-422.h264",
            "H.264 High 4:2:2 profile",
        ),
        (
            "pieria-headers/tests/files/h264/high444.h264",
            "H.264 High 4:4:4 profiles",
        ),
    ];
    for (path, what) in cases {
        assert_eq!(refusal(&crates().join(path)), what, "{path}");
    }
}

#[test]
fn every_cabac_init_idc_matches_ffmpeg() {
    // cabac_init_idc 2, with and without 8x8 transforms, and 1 with them: the context values
    // of tables 9-21 and 9-24 those use, beyond idc 0's and idc 1's without 8x8 transforms.
    for name in ["cabac-idc2", "cabac-idc2-4x4", "cabac-idc1-8x8"] {
        matches(
            &crates().join(format!("pieria-h264/tests/files/{name}.h264")),
            None,
        );
    }
}

#[test]
fn a_joined_stream_puts_out_every_frame_of_each_size() {
    // 128x96, 96x64, 128x96, six frames each with B-frames: the frames waiting at each IDR
    // picture that changes the size go out before it, none dropped.
    let path = crates().join("pieria-h264/tests/files/joined-a-b-a.h264");
    matches(&path, None);
    let (_, sizes, _) = decode(&path).unwrap();
    let want: Vec<[u32; 2]> = [[128, 96], [96, 64], [128, 96]]
        .iter()
        .flat_map(|&s| [s; 6])
        .collect();
    assert_eq!(sizes, want);
}

#[test]
fn a_slice_cut_mid_residual_leaves_no_levels_behind() {
    // `cavlc-main` with its sixth NAL unit, the second slice of its second picture, cut to its
    // first 104 bytes, inside a macroblock's residual. The levels of that macroblock's blocks
    // read before the cut must not reach the next macroblock decoded (in the next slice): the
    // CRC-32s below are of the frames decoded with them cleared. Left behind, they change
    // every frame from the second on.
    let data = std::fs::read(crates().join("pieria-h264/tests/files/cavlc-main.h264")).unwrap();
    let mut cut = Vec::new();
    for (i, nal) in annex_b(&data).into_iter().enumerate() {
        cut.extend_from_slice(&[0, 0, 1]);
        cut.extend_from_slice(if i == 5 { &nal[..104] } else { nal });
    }
    let path = std::env::temp_dir().join(format!("pieria-h264-cut-{}.h264", std::process::id()));
    std::fs::write(&path, &cut).unwrap();
    let decoded = decode(&path);
    std::fs::remove_file(&path).unwrap();
    let (crcs, _, stats) = decoded.unwrap();
    assert_eq!(
        crcs,
        [
            0x404096ea, 0xed7eaf22, 0x9a61e252, 0x76cd69a8, 0xc4e14d18, 0x858dbbf0, 0x9d59e48a,
            0xe22eca12, 0x8a75f8fe, 0xed9d7b8d,
        ]
    );
    assert_eq!((stats.damaged_slices, stats.concealed_macroblocks), (1, 15));
}

#[test]
fn lost_macroblocks_follow_the_motion_around_them() {
    // One slice of each stream cut to a third: a P picture's, a B picture's and a field's. The
    // whole streams' frames tell how far off the concealed ones are, in squared differences
    // summed over every frame. Copied from the same place in the last reference picture, the
    // lost macroblocks leave more than ten times what is allowed here.
    for (path, unit, allowed) in [
        ("pieria-gpu/tests/files/pyramid-176x144.h264", 5, 1_000_000),
        ("pieria-h264/tests/files/cavlc-main.h264", 12, 30_000),
        ("pieria-h264/tests/files/paff-mixed.h264", 14, 80_000),
    ] {
        let data = std::fs::read(crates().join(path)).unwrap();
        let mut cut = Vec::new();
        for (i, nal) in annex_b(&data).into_iter().enumerate() {
            cut.extend_from_slice(&[0, 0, 1]);
            cut.extend_from_slice(if i == unit {
                &nal[..nal.len() / 3]
            } else {
                nal
            });
        }
        let (whole, one) = (planes(&data, 1), planes(&cut, 1));
        assert_eq!(whole.len(), one.len(), "{path}");
        let off: u64 = (whole.iter().zip(&one))
            .map(|(a, b)| u64::from(a.abs_diff(*b)).pow(2))
            .sum();
        assert!(off > 0 && off < allowed, "{path}: {off}");
        assert_eq!(planes(&cut, 4), one, "{path}: on four threads");
    }
}

/// The frames of `data`, one after another, decoded on `threads` worker threads.
fn planes(data: &[u8], threads: usize) -> Vec<u8> {
    pieria_h264::decode_threaded(Threads::new(threads), Limits::default(), |d| {
        let mut all = Vec::new();
        let mut sink = |f: &Frame<'_>| {
            all.extend_from_slice(f.data);
            Ok(())
        };
        for nal in annex_b(data) {
            d.push(nal, &mut sink).unwrap();
        }
        d.finish(&mut sink).unwrap();
        all
    })
    .unwrap()
}

/// Decodes `path` with its pictures on `threads` worker threads.
fn decode_on(path: &Path, threads: usize) -> Result<Decoded, DecodeError> {
    decode_bytes(&std::fs::read(path).unwrap(), threads).1
}

/// Decodes `data` with its pictures on `threads` worker threads: the frames' CRC-32s handed
/// on before any error, and the result.
fn decode_bytes(data: &[u8], threads: usize) -> (Vec<u32>, Result<Decoded, DecodeError>) {
    let mut before = Vec::new();
    let result = pieria_h264::decode_threaded(Threads::new(threads), Limits::default(), |d| {
        let mut crcs = Vec::new();
        let mut sizes = Vec::new();
        let mut sink = |f: &Frame<'_>| {
            crcs.push(crc32_ieee(f.data));
            sizes.push(f.size);
            Ok(())
        };
        let mut run = || {
            for nal in annex_b(data) {
                d.push(nal, &mut sink)?;
            }
            d.finish(&mut sink)
        };
        let r = run();
        before.clone_from(&crcs);
        r.map(|()| (crcs, sizes, d.stats()))
    })
    .unwrap();
    (before, result)
}

#[test]
fn every_thread_count_gives_the_same_frames_and_stats() {
    let own = [
        "cavlc-intra-nodb",
        "cavlc-intra",
        "cavlc-main",
        "cavlc-high",
        "cabac-temporal",
        "cabac-weights",
        "cabac-idc1",
        "crop-122x92",
        "joined-a-b-a",
    ]
    .map(|n| format!("pieria-h264/tests/files/{n}.h264"));
    let others = [
        "pieria-gpu/tests/files/high-176x144.h264",
        "pieria-gpu/tests/files/pyramid-176x144.h264",
        "pieria-vaapi/tests/files/h264-cavlc-176x144.h264",
        "pieria-vaapi/tests/files/h264-cqm-176x144.h264",
        "pieria-vaapi/tests/files/h264-baseline-174x142.h264",
        "pieria-vaapi/tests/files/h264-gaps-176x144.h264",
    ]
    .map(String::from);
    for path in own.iter().chain(&others) {
        let path = crates().join(path);
        let one = decode(&path).unwrap();
        for threads in [2, 3, 8] {
            let many = decode_on(&path, threads).unwrap();
            assert_eq!(many.0, one.0, "{}: {threads} threads", path.display());
            assert_eq!(many.1, one.1, "{}: {threads} threads", path.display());
            assert_eq!(many.2, one.2, "{}: {threads} threads", path.display());
        }
    }
}

#[test]
fn threads_hand_on_what_one_thread_does_before_a_refusal() {
    // A stream that turns to High 4:4:4 after ten pictures: every frame one thread hands on
    // before refusing it, threads hand on too, then the same refusal.
    let mut data =
        std::fs::read(crates().join("pieria-h264/tests/files/cabac-weights.h264")).unwrap();
    data.extend(
        std::fs::read(crates().join("pieria-headers/tests/files/h264/high444.h264")).unwrap(),
    );
    let (one, refused) = decode_bytes(&data, 1);
    assert!(matches!(
        refused,
        Err(DecodeError::Stream(Error::Unsupported { .. }))
    ));
    assert!(!one.is_empty());
    for threads in [2, 3, 8] {
        let (many, refused) = decode_bytes(&data, threads);
        assert_eq!(many, one, "{threads} threads");
        assert!(matches!(
            refused,
            Err(DecodeError::Stream(Error::Unsupported { .. }))
        ));
    }
}

#[test]
fn threads_refuse_what_one_thread_refuses() {
    let path = crates().join("pieria-headers/tests/files/h264/high444.h264");
    match decode_on(&path, 3) {
        Err(DecodeError::Stream(Error::Unsupported { what, .. })) => {
            assert_eq!(what, "H.264 High 4:4:4 profiles");
        }
        other => panic!("not refused: {other:?}"),
    }
}

/// Decodes `path` on `threads` threads into a sink that fails on its `fail`-th call: how many
/// times it was called, the error, and the stats.
fn failing_sink(path: &Path, threads: usize, fail: usize) -> (usize, String, Stats) {
    let data = std::fs::read(path).unwrap();
    pieria_h264::decode_threaded(Threads::new(threads), Limits::default(), |d| {
        let mut calls = 0;
        let mut sink = |_: &Frame<'_>| {
            calls += 1;
            if calls == fail {
                return Err(std::io::Error::other("full"));
            }
            Ok(())
        };
        let mut run = || {
            for nal in annex_b(&data) {
                d.push(nal, &mut sink)?;
            }
            d.finish(&mut sink)
        };
        let error = run().unwrap_err();
        let error = format!("{error:?}");
        (calls, error, d.stats())
    })
    .unwrap()
}

#[test]
fn a_failing_sink_is_called_alike_on_every_thread_count() {
    let path = crates().join("pieria-h264/tests/files/cabac-temporal.h264");
    for fail in [1, 3, 7] {
        let one = failing_sink(&path, 1, fail);
        assert_eq!(one.0, fail);
        for threads in [2, 3, 8] {
            let many = failing_sink(&path, threads, fail);
            assert_eq!(many, one, "sink failing on call {fail}, {threads} threads");
        }
    }
}

#[test]
fn a_tall_picture_matches_ffmpeg_on_every_thread_count() {
    // 24 macroblock rows, B-frames and motion down the picture: pictures wait for rows of
    // their references far below the first window of rows.
    let path = crates().join("pieria-h264/tests/files/tall-64x384.h264");
    matches(&path, None);
    let want = expected(&path);
    for threads in [2, 3, 8] {
        let (crcs, _, stats) = decode_on(&path, threads).unwrap();
        assert_eq!(crcs, want, "{threads} threads");
        assert_eq!(stats.damaged_slices, 0);
    }
}

/// Damaged copies of the committed streams: each cut short, or with bytes flipped, inside one
/// of its slices.
fn damaged() -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    for name in [
        "cavlc-main",
        "cabac-temporal",
        "cabac-weights",
        "tall-64x384",
    ] {
        let data =
            std::fs::read(crates().join(format!("pieria-h264/tests/files/{name}.h264"))).unwrap();
        let nals = annex_b(&data);
        for (k, (target, how)) in [(3, 0), (5, 1), (7, 2), (9, 0), (11, 1)].iter().enumerate() {
            let mut copy = Vec::new();
            for (i, nal) in nals.iter().enumerate() {
                copy.extend_from_slice(&[0, 0, 1]);
                let mut nal = nal.to_vec();
                if i == *target && nal.len() > 8 {
                    let at = 4 + (nal.len() - 4) * (k + 2) / 9;
                    match how {
                        0 => nal.truncate(at),
                        1 => nal[at] ^= 0x5A,
                        _ => nal[at..].iter_mut().step_by(7).for_each(|b| *b = !*b),
                    }
                }
                copy.extend_from_slice(&nal);
            }
            out.push(copy);
        }
    }
    out
}

#[test]
fn damaged_streams_decode_alike_on_every_thread_count() {
    let mut damaged_slices = 0;
    for (i, data) in damaged().iter().enumerate() {
        let (_, one) = decode_bytes(data, 1);
        let one = one.unwrap();
        damaged_slices += one.2.damaged_slices;
        for threads in [2, 3, 8] {
            let (_, many) = decode_bytes(data, threads);
            let many = many.unwrap();
            assert_eq!(many.0, one.0, "copy {i}, {threads} threads");
            assert_eq!(many.2, one.2, "copy {i}, {threads} threads");
        }
    }
    // The copies are damaged: most break a slice off.
    assert!(damaged_slices >= 10, "{damaged_slices}");
}

#[test]
fn after_the_sink_fails_the_decoder_is_finished_on_every_thread_count() {
    // The sink fails on its 2nd call; the caller goes on pushing every unit and finishing.
    // Each call from the failure on is refused with the same error (on threads the failure
    // may come out of a later call than on one), the sink isn't called again, and the stats
    // stay where they were when it failed.
    let data = std::fs::read(crates().join("pieria-h264/tests/files/cabac-temporal.h264")).unwrap();
    let run = |threads: usize| {
        pieria_h264::decode_threaded(Threads::new(threads), Limits::default(), |d| {
            let mut calls = 0;
            let mut sink = |_: &Frame<'_>| {
                calls += 1;
                if calls == 2 {
                    return Err(std::io::Error::other("full"));
                }
                Ok(())
            };
            let mut errors = Vec::new();
            let mut at_failure = None;
            for nal in annex_b(&data) {
                if let Err(e) = d.push(nal, &mut sink) {
                    at_failure.get_or_insert(d.stats());
                    errors.push(e);
                }
            }
            errors.push(d.finish(&mut sink).unwrap_err());
            at_failure.get_or_insert(d.stats());
            // Finishing again is refused too, with nothing changed.
            errors.push(d.finish(&mut sink).unwrap_err());
            (
                calls,
                errors.first().cloned(),
                errors.iter().all(|e| *e == errors[0]),
                at_failure,
                d.stats(),
            )
        })
        .unwrap()
    };
    let one = run(1);
    assert_eq!(one.0, 2);
    assert!(one.2, "every call refused alike");
    assert_eq!(one.3, Some(one.4), "stats moved after the failure");
    for threads in [2, 3, 8] {
        assert_eq!(run(threads), one, "{threads} threads");
    }
}
