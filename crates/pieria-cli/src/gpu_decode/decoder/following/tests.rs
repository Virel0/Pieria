use std::cell::{OnceCell, RefCell};
use std::rc::Rc;

use pieria_gpu::decode::Frame;
use pieria_gpu::picture::Matrix;
use pieria_headers::nal::annex_b;

use super::process::{Container, Wanted};
use super::*;
use crate::gpu_decode::container::Presented;
use crate::gpu_decode::{Api, cpu, nvdec};

/// A test stream of two sequences joined whose colour differs.
struct Joined {
    codec: Codec,
    name: &'static str,
    /// Processing that takes the colour in.
    wanted: Wanted,
    /// Whether a unit is the first of a sequence, from its first byte.
    starts: fn(u8) -> bool,
}

fn joined() -> [Joined; 2] {
    let matrix = Wanted {
        matrix: Some(Matrix::Bt709),
        ..Wanted::default()
    };
    let tonemap = Wanted {
        tonemap: Some(203),
        depth: Some(8),
        ..Wanted::default()
    };
    [
        Joined {
            codec: Codec::H264,
            name: "h264-colour-change-96x64.h264",
            wanted: matrix,
            starts: |header| header & 0x1F == 7,
        },
        Joined {
            codec: Codec::H265,
            name: "hevc-colour-change-96x64.h265",
            wanted: tonemap,
            starts: |header| (header >> 1) & 0x3F == 32,
        },
    ]
}

/// The units of `stream`, and how many of them come before its second sequence.
fn units(stream: &Joined) -> (Vec<Vec<u8>>, usize) {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files/joined")
        .join(stream.name);
    let data = std::fs::read(path).unwrap();
    let units: Vec<Vec<u8>> = annex_b(&data).into_iter().map(<[u8]>::to_vec).collect();
    let mut starting = (0..units.len()).filter(|&i| (stream.starts)(units[i][0]));
    let second = starting.nth(1).expect("a second sequence");
    assert_eq!(starting.next(), None, "a third sequence");
    (units, second)
}

/// Feeds `units` to a decoder on the processor, each in a file's frame of its own from
/// `times` where given, without processing: what each picture would be processed with.
fn given(codec: Codec, units: &[Vec<u8>], wanted: &Wanted, times: bool) -> Vec<Process> {
    let limits = Limits::default();
    let vulkan = OnceCell::new();
    let presented = Rc::new(RefCell::new(Presented::new((1, 24))));
    let mut got = Vec::new();
    cpu::with_decoder(codec, (None, &limits), Some((&vulkan, 0)), |d| {
        let container = times.then(|| Times::Container(presented.clone()));
        let mut following =
            Following::new(d, wanted, codec, None, container, &Container::default());
        for (pts, unit) in units.iter().map(Some).chain([None]).enumerate() {
            let mut tags = Vec::new();
            let mut sink = |f: &Frame<'_>| {
                tags.push(f.tag);
                Ok(())
            };
            if let Some(unit) = unit {
                presented.borrow_mut().read(pts as i64);
                following.take_in(unit)?;
            }
            let Decoder::Hosted(hosted) = &mut *following.decoder else {
                panic!("the processor's pictures aren't processed");
            };
            match unit {
                Some(unit) => hosted.inner_mut().push(unit, &mut sink)?,
                None => hosted.inner_mut().finish(&mut sink)?,
            }
            got.extend(tags.into_iter().map(|t| hosted.process_of(t).unwrap()));
        }
        Ok(())
    })
    .map_err(|s| s.failure.message)
    .unwrap();
    got
}

/// Each picture of two sequences joined is given what its own sequence, alone, gives it, whether
/// a file numbers the units or nothing does.
#[test]
fn pictures_are_given_their_own_sequences_processing() {
    for stream in joined() {
        let (units, second) = units(&stream);
        let Joined {
            codec,
            name,
            wanted,
            ..
        } = stream;
        for times in [false, true] {
            let alone =
                [&units[..second], &units[second..]].map(|u| given(codec, u, &wanted, times));
            assert_eq!((alone[0].len(), alone[1].len()), (9, 9), "{name}");
            assert_ne!(alone[0][8], alone[1][0], "{name}");
            let together = given(codec, &units, &wanted, times);
            assert_eq!(together, alone.concat(), "{name}, numbered: {times}");
        }
    }
}

/// The pictures `decoder` makes of `units`, processed as `wanted`.
fn processed(
    decoder: &mut Decoder<'_>,
    codec: Codec,
    units: &[Vec<u8>],
    wanted: &Wanted,
) -> Result<Vec<Vec<u8>>, Stopped> {
    let mut got = Vec::new();
    let mut sink = |f: &Frame<'_>| {
        got.push(f.data.to_vec());
        Ok(())
    };
    let container = Container::default();
    let mut following = Following::new(decoder, wanted, codec, None, None, &container);
    for unit in units {
        following.push(unit, &mut sink)?;
    }
    following.finish(&mut sink)?;
    Ok(got)
}

/// Checks that two sequences joined come out as each does alone, also the first one's last
/// pictures, which wait in the decoder when the second one's parameter sets come. `decode` gives
/// the pictures of some units.
fn joined_come_out_as_alone(decode: impl Fn(Codec, &[Vec<u8>], &Wanted) -> Vec<Vec<u8>>) {
    for stream in joined() {
        let (units, second) = units(&stream);
        let Joined {
            codec,
            name,
            wanted,
            ..
        } = stream;
        let alone = [&units[..second], &units[second..]].map(|u| decode(codec, u, &wanted));
        assert_eq!((alone[0].len(), alone[1].len()), (9, 9), "{name}");
        let together = decode(codec, &units, &wanted);
        assert_eq!(together.len(), 18, "{name}");
        let other: Vec<usize> = (0..18)
            .filter(|&i| together[i] != alone[i / 9][i % 9])
            .collect();
        assert_eq!(other, [0; 0], "{name}: pictures processed otherwise");
    }
}

#[test]
#[ignore = "needs a GPU whose Vulkan driver runs compute shaders"]
fn the_processors_pictures_are_processed_with_their_own_sequences_colour() {
    let limits = Limits::default();
    let devices = pieria_gpu::capabilities(&limits).devices;
    let device = devices.iter().position(|d| d.kind != "cpu").expect("a GPU");
    joined_come_out_as_alone(|codec, units, wanted| {
        let vulkan = OnceCell::new();
        let host = Some((&vulkan, device));
        cpu::with_decoder(codec, (None, &limits), host, |d| {
            processed(d, codec, units, wanted)
        })
        .map_err(|s| s.failure.message)
        .unwrap()
    });
}

#[test]
#[ignore = "needs a GPU whose Vulkan driver decodes H.264 and H.265 and runs compute shaders"]
fn vulkan_videos_pictures_are_processed_with_their_own_sequences_colour() {
    let limits = Limits::default();
    joined_come_out_as_alone(|codec, units, wanted| {
        nvdec::with_decoder((Api::Vulkan, codec, None), (None, &limits), |d| {
            processed(d, codec, units, wanted)
        })
        .map_err(|s| s.failure.message)
        .unwrap()
    });
}
