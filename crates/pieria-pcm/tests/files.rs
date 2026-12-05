//! Every test file decoded and checked against ffmpeg's decode of it, byte for byte, through the
//! MD5 that make.sh recorded in expected.txt.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

use std::ops::ControlFlow;

use pieria_core::Limits;
use pieria_flac::Md5;
use pieria_headers::dts_uhd::channel::{C, L, LFE1, LS, LSR, LSS, R, RS, RSR, RSS};
use pieria_pcm::{Audio, Container, Encoding, PcmFile, each_block, read};

fn path(name: &str) -> String {
    format!("{}/tests/files/{name}", env!("CARGO_MANIFEST_DIR"))
}

fn open(name: &str) -> (Vec<u8>, PcmFile) {
    let bytes = std::fs::read(path(name)).unwrap();
    let file = read(&bytes, &Limits::default()).unwrap();
    (bytes, file)
}

/// The file's samples as ffmpeg writes them with `-f s32le` or `-f f32le`: interleaved,
/// little-endian, integers shifted up to fill 32 bits.
fn as_ffmpeg_writes(bytes: &[u8], file: &PcmFile) -> (Vec<u8>, u64) {
    let mut out = Vec::new();
    let frames = each_block(bytes, file, &Limits::default(), |block| {
        match block {
            Audio::Int(block) => {
                let mut samples = Vec::new();
                block.interleave(&mut samples);
                let shift = 32 - u32::from(block.bits_per_sample);
                out.extend(samples.iter().flat_map(|s| (s << shift).to_le_bytes()));
            }
            Audio::Float(block) => {
                let mut samples = Vec::new();
                block.interleave(&mut samples);
                out.extend(samples.iter().flat_map(|s| s.to_le_bytes()));
            }
        }
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    (out, frames)
}

fn hex(digest: [u8; 16]) -> String {
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn every_file_decodes_as_ffmpeg_decodes_it() {
    let expected = std::fs::read_to_string(path("expected.txt")).unwrap();
    let mut checked = 0;
    for line in expected.lines() {
        let [name, format, frames, sum] = line.split(' ').collect::<Vec<_>>()[..] else {
            panic!("{line}");
        };
        let (bytes, file) = open(name);
        assert_eq!(file.encoding.is_float(), format == "f32le", "{name}");
        assert_eq!(file.frames.to_string(), frames, "{name}");
        let (out, read) = as_ffmpeg_writes(&bytes, &file);
        assert_eq!(read, file.frames, "{name}");
        let mut md5 = Md5::new();
        md5.update(&out);
        assert_eq!(hex(md5.finish()), sum, "{name}");
        checked += 1;
    }
    assert_eq!(checked, 18);
}

#[test]
fn headers() {
    let (_, f) = open("s16.wav");
    assert_eq!(
        (
            f.container,
            f.sample_rate,
            f.channels,
            f.valid_bits,
            f.speakers
        ),
        (Container::Wave, 44_100, 2, 16, Some(L | R))
    );
    assert_eq!(f.order, [L, R]);
    let (_, f) = open("u8.wav");
    assert_eq!((f.encoding, f.speakers), (Encoding::Unsigned8, Some(C)));
    let (_, f) = open("rf64.wav");
    assert_eq!((f.container, f.frames), (Container::Rf64, 480));
    let (_, f) = open("s24.aiff");
    let be24 = Encoding::Signed {
        bytes: 3,
        big_endian: true,
    };
    assert_eq!(
        (f.container, f.sample_rate, f.encoding),
        (Container::Aiff, 96_000, be24)
    );
    let (_, f) = open("sowt.aifc");
    let le16 = Encoding::Signed {
        bytes: 2,
        big_endian: false,
    };
    assert_eq!((f.container, f.encoding), (Container::AiffC, le16));
    let (_, f) = open("fl64.aifc");
    let f64be = Encoding::Float {
        bytes: 8,
        big_endian: true,
    };
    assert_eq!(
        (f.encoding, f.valid_bits, f.sample_rate),
        (f64be, 64, 32_000)
    );
    let (_, f) = open("s32.aiff");
    assert_eq!(f.order, [L, R, C]);
}

#[test]
fn channel_masks_give_the_speakers_in_order() {
    // ffmpeg's 5.1 is the back pair (mask 0x3F), 5.1(side) the side pair (0x60F); 7.1 has both
    // (0x63F).
    let (_, f) = open("surround.wav");
    assert_eq!(f.order, [L, R, C, LFE1, LS, RS]);
    let (_, f) = open("surround-s24.wav");
    assert_eq!(f.order, [L, R, C, LFE1, LS, RS]);
    assert_eq!(f.speakers, Some(L | R | C | LFE1 | LS | RS));
    let (_, f) = open("surround-f32.wav");
    assert_eq!(f.order, [L, R, C, LFE1, LSR, RSR, LSS, RSS]);
}
