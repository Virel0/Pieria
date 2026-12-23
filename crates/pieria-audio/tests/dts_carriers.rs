//! DTS-HD file wrappers assembled from the generated
//! raw streams used by pieria-dts. The wrapper must preserve the exact samples.
#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

use std::ops::ControlFlow;
use std::path::Path;

use pieria_audio::{Audio, each_block};
use pieria_core::{Error, Limits, Source};
use pieria_probe::Codec;

fn raw(name: &str) -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-dts/tests/files")
        .join(name);
    std::fs::read(path).unwrap()
}

fn chunk(file: &mut Vec<u8>, name: &[u8; 8], payload: &[u8]) {
    file.extend(name);
    file.extend((payload.len() as u64).to_be_bytes());
    file.extend(payload);
}

fn wrapper(payload: &[u8], frames: u32, skip: u16, keep: u32) -> Vec<u8> {
    let mut file = Vec::new();
    chunk(&mut file, b"DTSHDHDR", &[0; 16]);
    chunk(&mut file, b"IGNORED!", b"STRMDATA");
    let mut track = vec![0, 0, 5, 0, 0xbb, 0x80];
    track.extend(frames.to_be_bytes());
    track.extend(512u16.to_be_bytes());
    track.push(0);
    track.extend(keep.to_be_bytes());
    track.extend([0, 0]);
    track.extend(skip.to_be_bytes());
    chunk(&mut file, b"AUPR-HDR", &track);
    chunk(&mut file, b"STRMDATA", payload);
    chunk(&mut file, b"TRAILING", payload);
    file
}

fn integers(data: &(impl Source + Sync + ?Sized)) -> Result<Vec<Vec<i32>>, Error> {
    let mut out: Vec<Vec<i32>> = vec![];
    let r = each_block(data, None, &Limits::default(), |audio, speakers| {
        let Audio::Int(block) = audio else {
            panic!("lossless stream reduced to core")
        };
        out.resize_with(speakers.len(), Vec::new);
        for (c, dst) in out.iter_mut().enumerate() {
            dst.extend(block.channel(c).unwrap());
        }
        Ok(ControlFlow::Continue(()))
    })?;
    assert_eq!(r.codec, Codec::Dts);
    assert_eq!(r.damaged, 0);
    Ok(out)
}

#[test]
fn lossless_priming_and_tail_on_both_sides_of_the_read_window() {
    for name in ["xll-16bit.dtshd", "xll-core.dtshd"] {
        let payload = raw(name).repeat(6);
        let plain = integers(&payload).unwrap();
        assert_eq!(plain[0].len(), 9216);
        let trimmed = integers(&wrapper(&payload, 18, 1024, 8100)).unwrap();
        for (a, b) in plain.iter().zip(trimmed.iter()) {
            assert_eq!(&a[1024..9124], b);
        }
        assert_eq!(plain.len(), trimmed.len());
        let untrimmed = integers(&wrapper(&payload, 18, 0, 0)).unwrap();
        assert_eq!(untrimmed, plain);
    }
}

#[test]
fn reject_missing_data_invalid_counts_and_unsupported_extensions() {
    let plain = raw("xll-core.dtshd");
    assert!(integers(&wrapper(&plain, 3, 1000, 1000)).is_err());
    assert!(integers(&wrapper(&plain, 4, 0, 2000)).is_err());
    let mut broken = plain.clone();
    broken[0] = 0;
    assert!(integers(&wrapper(&broken, 3, 0, 1000)).is_err());
    let only_core = plain
        .windows(4)
        .position(|w| w == [0x64, 0x58, 0x20, 0x25])
        .unwrap();
    let mixed = [plain.as_slice(), &plain[..only_core]].concat();
    assert!(integers(&wrapper(&mixed, 4, 0, 2048)).is_err());
    let unsupported = raw("ext-refused.dts");
    assert!(integers(&wrapper(&unsupported, 3, 0, 1000)).is_err());
}

#[test]
fn respects_allocation_limits_stops_on_request_and_rejects_other_indexes() {
    let file = wrapper(&raw("xll-core.dtshd").repeat(6), 18, 0, 0);
    let small = Limits {
        max_allocation: 1024,
        ..Limits::default()
    };
    assert!(matches!(
        each_block(&file, None, &small, |_, _| panic!()),
        Err(Error::TooLarge { .. })
    ));
    let limits = Limits::default();
    assert!(each_block(&file, Some(1), &limits, |_, _| panic!()).is_err());
    let got = each_block(&file, Some(0), &limits, |_, _| Ok(ControlFlow::Break(()))).unwrap();
    assert_eq!(got.samples, 512);
}

#[test]
fn short_host_reads_stay_inside_the_first_stream() {
    struct Remote<'a>(&'a [u8]);

    impl Source for Remote<'_> {
        fn size(&self) -> Option<u64> {
            None
        }

        fn read_at(&self, offset: u64, output: &mut [u8]) -> std::io::Result<usize> {
            assert!(output.len() <= 64 * 1024);
            assert!(offset + output.len() as u64 <= self.0.len() as u64);
            let count = output.len().min(7);
            self.0.read_at(offset, &mut output[..count])
        }
    }

    let payload = raw("xll-core.dtshd").repeat(6);
    let file = wrapper(&payload, 18, 1024, 8100);
    let end = file.len() - payload.len() - 16;
    let remote = Remote(&file[..end]);
    assert_eq!(integers(&remote).unwrap(), integers(&file).unwrap());
}

#[test]
fn trim_counted_at_another_rate_than_the_decoded_one() {
    // A header at 96 kHz over a stream that decodes at 48: twice the samples for the same trim.
    let payload = raw("xll-core.dtshd").repeat(6);
    let plain = integers(&payload).unwrap();
    let mut file = wrapper(&payload, 18, 2048, 16_200);
    let timing = file.windows(8).position(|w| w == b"AUPR-HDR").unwrap() + 16;
    file[timing + 3..timing + 6].copy_from_slice(&96_000u32.to_be_bytes()[1..]);
    file[timing + 10..timing + 12].copy_from_slice(&1024u16.to_be_bytes());
    let trimmed = integers(&file).unwrap();
    for (a, b) in plain.iter().zip(&trimmed) {
        assert_eq!(&a[1024..9124], b);
    }
}
