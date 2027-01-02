//! The field shown first of each frame, as ffprobe's `interlaced_frame` and `top_field_first` have
//! it.

use pieria_gpu::decode::Codec;
use pieria_headers::nal::annex_b;

use super::super::with_decoder;
use super::*;
use crate::gpu_decode::decoder::Decoder;
use crate::gpu_decode::run::Stopped;
use crate::testing::crates;

/// A letter for each frame the units decode to: `t` or `b` for the field shown first, `-` for none.
/// Each unit `opens` says starts a picture, or a field coded as one, and those after it have a tag
/// of their own.
fn letters(codec: Codec, units: &[&[u8]], opens: fn(&[u8]) -> bool) -> String {
    let limits = Limits::default();
    let told = with_decoder(codec, (None, &limits), None, |decoder| {
        let Decoder::Cpu(decoder) = decoder else {
            panic!("decoded elsewhere")
        };
        let fields = decoder.follow_fields();
        let mut letters = String::new();
        let mut sink = |_: &pieria_gpu::decode::Frame<'_>| {
            letters.push(match fields.take() {
                Some(First::Top) => 't',
                Some(First::Bottom) => 'b',
                None => '-',
            });
            Ok(())
        };
        let mut tag = 0;
        for unit in units {
            tag += u64::from(opens(unit));
            decoder.set_tag(Some(tag));
            decoder.push(unit, &mut sink)?;
        }
        decoder.finish(&mut sink)?;
        Ok::<_, Stopped>(letters)
    });
    told.unwrap_or_else(|_| panic!("{codec:?} doesn't decode"))
}

fn read(name: &str) -> Vec<u8> {
    std::fs::read(crates().join(name)).unwrap()
}

#[test]
fn h264s_frames_say_which_field_is_first() {
    for (name, want) in [
        // Frames of pairs of field and frame macroblocks, and fields coded as pictures.
        ("mbaff-cabac", "tttttttttttt"),
        ("paff-fields", "tttttttttttt"),
        ("mbaff-paff", "tttttttttttt"),
        // Field pictures among frames that are whole.
        ("paff-mixed", "tt---ttt---t"),
    ] {
        let data = read(&format!("pieria-h264/tests/files/{name}.h264"));
        // A slice whose first macroblock is the picture's.
        let opens = |unit: &[u8]| matches!(unit[0] & 0x1F, 1 | 5) && unit[1] & 0x80 != 0;
        let got = letters(Codec::H264, &annex_b(&data), opens);
        assert_eq!(got, want, "{name}");
    }
}

#[test]
fn vc1s_frames_say_which_field_is_first() {
    for (name, want) in [
        ("interlaced-all", "ttttttttttt"),
        ("fields-among-frames", "tttt----ttttttt"),
        ("advanced-all", "-----------"),
    ] {
        let data = read(&format!("pieria-vc1/tests/files/{name}.vc1"));
        let got = letters(Codec::Vc1, &annex_b(&data), |unit| unit[0] == 0x0D);
        assert_eq!(got, want, "{name}");
    }
}

#[test]
fn mpegs_frames_say_which_field_is_first() {
    for (codec, name, want) in [
        (
            Codec::Mpeg2,
            "pieria-nvenc/tests/files/mpeg2-interlaced-176x144.m2v",
            "t".repeat(24),
        ),
        (
            Codec::Mpeg4,
            "pieria-mpeg4/tests/files/interlaced.m4v",
            "t".repeat(9),
        ),
        (
            Codec::Mpeg4,
            "pieria-mpeg4/tests/files/half.m4v",
            String::new(),
        ),
    ] {
        let data = read(name);
        let got = letters(codec, &[&data], |_| true);
        match want.is_empty() {
            true => assert!(!got.is_empty() && got.chars().all(|c| c == '-'), "{name}"),
            false => assert_eq!(got, want, "{name}"),
        }
    }
}

#[test]
fn a_codec_of_whole_frames_says_nothing() {
    let data = read("pieria-cli/tests/files/hevc-main10-176x144.h265");
    let got = letters(Codec::H265, &annex_b(&data), |_| true);
    assert!(!got.is_empty() && got.chars().all(|c| c == '-'), "{got}");
}
