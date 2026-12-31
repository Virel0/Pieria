//! MPEG-2 decoding through NVDEC on a real NVIDIA GPU, compared with `pieria-mpeg2`'s frames: H.262
//! leaves the inverse DCT's last bit to the decoder (Annex A), so the GPU's samples may differ from
//! them, by more the further a frame is from the last I-frame. The tests that need a GPU are ignored
//! by default, as CI has none; run them on a machine with NVIDIA's driver with
//! `cargo test -p pieria-nvenc --test mpeg2 -- --ignored --test-threads=1`.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use pieria_core::Limits;
use pieria_gpu::decode::{DecodeError, Frame};
use pieria_nvenc::nvdec::{Lending, Mpeg2Decoder, Sink};
use pieria_nvenc::{Error, GpuPicture};

/// Every stream, the most a sample may differ by, and the most samples may differ by on average, in
/// thousandths. The field pictures' coefficients leave every inverse DCT one answer. In the others the
/// differences are carried along until the next I-picture; these are what an NVIDIA GPU was measured at, where
/// ffmpeg through NVDEC differed as much (docs/observations/nvdec-mpeg2-decode.md).
const STREAMS: [(&str, u8, u64); 8] = [
    ("fields.m2v", 0, 0),
    ("progressive.m2v", 2, 100),
    ("interlaced.m2v", 2, 100),
    ("alternate.m2v", 1, 100),
    ("odd.m2v", 1, 100),
    ("odd-49x37.m2v", 1, 100),
    ("mpeg2-open-gop-176x144.m2v", 3, 100),
    ("mpeg2-interlaced-176x144.m2v", 3, 100),
];

/// A frame as it is put out: its size, its tag, and its samples as NV12.
type Shown = ([u32; 2], Option<u64>, Vec<u8>);

/// A test file: this crate's (`tests/files/make.sh`), or else `pieria-mpeg2`'s.
fn file(name: &str) -> Vec<u8> {
    let crates = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    ["pieria-nvenc", "pieria-mpeg2"]
        .iter()
        .find_map(|c| std::fs::read(crates.join(c).join("tests/files").join(name)).ok())
        .unwrap()
}

/// What `pieria-mpeg2` makes of `data`.
fn on_the_processor(data: &[u8]) -> Vec<Shown> {
    let mut frames = Vec::new();
    let mut take = |p: &pieria_mpeg2::Picture<'_>| {
        let mut nv12: Vec<u8> = p.lines(0).flatten().copied().collect();
        for (cb, cr) in p.lines(1).zip(p.lines(2)) {
            nv12.extend(cb.iter().zip(cr).flat_map(|(&b, &r)| [b, r]));
        }
        frames.push(([p.sequence.width, p.sequence.height], p.tag, nv12));
    };
    let mut decoder = pieria_mpeg2::Decoder::new(Limits::default());
    for (n, piece) in (0..).zip(data.chunks(1000)) {
        decoder.set_tag(Some(n));
        decoder.push(piece, &mut take).unwrap();
    }
    decoder.finish(&mut take).unwrap();
    frames
}

/// Decodes `data` through NVDEC into `sink`, its pictures left on the GPU where `lending` says so.
fn decode(data: &[u8], lending: Option<Lending>, sink: &mut Sink<'_>) -> Result<(), Error> {
    let mut decoder = Mpeg2Decoder::new(0, &Limits::default());
    if let Some(lending) = lending {
        decoder.set_lending(lending);
    }
    for (n, piece) in (0..).zip(data.chunks(1000)) {
        decoder.set_tag(Some(n));
        decoder.push(piece, sink)?;
    }
    decoder.finish(sink)
}

/// What the GPU makes of `data`, read out.
fn on_the_gpu(data: &[u8]) -> Result<Vec<Shown>, Error> {
    let mut frames = Vec::new();
    let mut take = |f: &Frame<'_>| {
        frames.push((f.size, f.tag, f.data.to_vec()));
        Ok(())
    };
    decode(data, None, &mut take)?;
    Ok(frames)
}

/// The largest difference between two streams' samples and the mean one, in thousandths, once their
/// frames were seen to be as many, of the same sizes, in the same order.
fn differences(got: &[Shown], want: &[Shown], what: &str) -> (u8, u64) {
    assert_eq!(got.len(), want.len(), "{what}: frames");
    let (mut most, mut sum, mut count) = (0, 0u64, 0u64);
    for (n, (got, want)) in got.iter().zip(want).enumerate() {
        assert_eq!((got.0, got.1), (want.0, want.1), "{what}: frame {n}");
        assert_eq!(got.2.len(), want.2.len(), "{what}: frame {n}");
        for (a, b) in got.2.iter().zip(&want.2) {
            most = most.max(a.abs_diff(*b));
            sum += u64::from(a.abs_diff(*b));
        }
        count += got.2.len() as u64;
    }
    (most, 1000 * sum / count.max(1))
}

#[test]
fn decoding_without_nvidias_driver_says_it_is_unavailable() {
    // On a machine with the driver this decodes the stream, which is also right.
    if let Err(e) = on_the_gpu(&file("mpeg2-open-gop-176x144.m2v")) {
        assert!(e.unavailable(), "{e}");
    }
}

/// Refused from the headers, before any driver is looked for.
#[test]
fn mpeg_1_and_422_are_unsupported_whatever_the_machine_has() {
    for name in ["mpeg1.m2v", "yuv422.m2v", "fields-422.m2v"] {
        let refused = on_the_gpu(&file(name)).unwrap_err();
        assert!(
            matches!(refused, Error::Decode(DecodeError::Unsupported(_))),
            "{name}: {refused}"
        );
    }
}

/// Progressive and interlaced frame pictures, field pictures, alternate scan, matrices of the stream's
/// own, open groups of pictures, and sizes that aren't whole macroblocks. Every stream is tried before
/// the test fails, so one run tells of them all.
#[test]
#[ignore = "needs an NVIDIA GPU and driver"]
fn decodes_every_frame_nearly_as_pieria_s_decoder_does() {
    let mut wrong = Vec::new();
    for (name, most, mean) in STREAMS {
        let data = file(name);
        match on_the_gpu(&data) {
            Ok(got) => {
                let seen = differences(&got, &on_the_processor(&data), name);
                eprintln!(
                    "{name}: at most {}, {} thousandths on average",
                    seen.0, seen.1
                );
                if seen.0 > most || seen.1 > mean {
                    wrong.push(format!("{name}: {seen:?}"));
                }
            }
            Err(e) => wrong.push(format!("{name}: {e}")),
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A stream that starts at an open group's I-picture: the B-pictures stored after it, which need the
/// group before, are left out as `pieria-mpeg2` leaves them out.
#[test]
#[ignore = "needs an NVIDIA GPU and driver"]
fn starts_at_an_open_group_without_its_leading_pictures() {
    let data = file("mpeg2-open-gop-176x144.m2v");
    let header = |from: usize| {
        let found = data[from..].windows(4).position(|w| w == [0, 0, 1, 0xB3]);
        found.map(|at| from + at)
    };
    let second = header(1).unwrap();
    let (got, want) = (
        on_the_gpu(&data[second..]).unwrap(),
        on_the_processor(&data[second..]),
    );
    assert!(want.len() < on_the_processor(&data).len());
    let seen = differences(&got, &want, "the second group on");
    assert!(seen.0 <= 3 && seen.1 <= 100, "{seen:?}");
}

/// The third slice of the second picture left out, as a lost packet leaves it out: the driver is given a
/// whole one that repeats the picture before, so every frame comes, as from `pieria-mpeg2`.
#[test]
#[ignore = "needs an NVIDIA GPU and driver"]
fn a_lost_slice_is_made_up() {
    let mut data = file("mpeg2-open-gop-176x144.m2v");
    let starts: Vec<usize> = (0..data.len() - 3)
        .filter(|&at| data[at..at + 3] == [0, 0, 1])
        .collect();
    let picture = starts.iter().filter(|&&at| data[at + 3] == 0).nth(1);
    let first = starts.iter().position(|at| Some(at) == picture).unwrap();
    let lost = (first..starts.len())
        .find(|&n| data[starts[n] + 3] == 3)
        .unwrap();
    data.drain(starts[lost]..starts[lost + 1]);
    let (got, want) = (on_the_gpu(&data).unwrap(), on_the_processor(&data));
    let seen = differences(&got, &want, "a slice lost");
    assert!(seen.0 <= 3 && seen.1 <= 100, "{seen:?}");
}

/// The pictures of `data`, of `of`, left on the GPU at `size` or their own.
fn kept(data: &[u8], of: [u32; 2], size: Option<[u32; 2]>) -> Vec<GpuPicture> {
    let pictures = Rc::new(RefCell::new(Vec::new()));
    let to = Rc::clone(&pictures);
    let lending = Lending {
        of,
        size,
        depth: None,
        to: Box::new(move |picture| to.borrow_mut().push(picture)),
    };
    let mut sink = |frame: &Frame<'_>| {
        assert!(frame.data.is_empty());
        Ok(())
    };
    decode(data, Some(lending), &mut sink).unwrap();
    pictures.take()
}

#[test]
#[ignore = "needs an NVIDIA GPU and driver"]
fn pictures_left_on_the_gpu_are_those_read_out() {
    for (name, of) in [
        ("fields.m2v", [96, 64]),
        ("mpeg2-open-gop-176x144.m2v", [176, 144]),
        ("mpeg2-interlaced-176x144.m2v", [176, 144]),
    ] {
        let data = file(name);
        let (kept, expected) = (kept(&data, of, None), on_the_gpu(&data).unwrap());
        assert_eq!(kept.len(), expected.len(), "{name}");
        let mut read = Vec::new();
        for (n, (picture, expected)) in kept.iter().zip(&expected).enumerate() {
            assert_eq!((picture.size(), picture.bit_depth()), (of, 8));
            picture.read(&mut read).unwrap();
            assert!(read == expected.2, "{name}, picture {n}");
        }
    }
}

#[test]
#[ignore = "needs an NVIDIA GPU and driver"]
fn pictures_left_on_the_gpu_come_at_the_size_asked_for() {
    // Each half picture's mean luma is within a level and a half of the whole one's.
    let mean = |luma: &[u8]| luma.iter().map(|&s| f64::from(s)).sum::<f64>() / luma.len() as f64;
    let data = file("mpeg2-open-gop-176x144.m2v");
    let whole = on_the_gpu(&data).unwrap();
    let halves = kept(&data, [176, 144], Some([88, 72]));
    assert_eq!(halves.len(), whole.len());
    let mut read = Vec::new();
    for (half, whole) in halves.iter().zip(&whole) {
        assert_eq!(half.size(), [88, 72]);
        half.read(&mut read).unwrap();
        assert_eq!(read.len(), 88 * 72 * 3 / 2);
        let (small, large) = (mean(&read[..88 * 72]), mean(&whole.2[..176 * 144]));
        assert!((small - large).abs() < 1.5, "{small} against {large}");
    }
}
