//! A file whose index points every sample at the same bytes, each sample all of its media data,
//! is refused before a copy writes more than the file holds, by the HLS copy and the Matroska
//! copy alike. Copied as the index says, its 11 KB would make 1.2 MB, and a larger file of the
//! same kind, its index a few bytes a sample, far more. So is one listing more samples than it
//! has bytes, all empty. What's counted is what's read: an AVI whose many slices the copy
//! rewrites into more bytes than the file holds still copies.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

use std::io::Cursor;
use std::ops::ControlFlow;
use std::path::Path;

use pieria_core::{Error, Limits};
use pieria_mkv::WriteError;
use pieria_remux::{File, Tracks, each_audio_packet, each_packet, to_matroska};

fn file() -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files/audio-overlapping.mp4");
    std::fs::read(path).unwrap()
}

#[test]
fn the_matroska_copy_refuses_samples_holding_more_than_the_file() {
    let data = file();
    let limits = Limits::default();
    let report = pieria_probe::probe(&data[..], &limits).unwrap();
    let movie = pieria_mp4::read(&data[..], &limits).unwrap();
    let mut out = Cursor::new(Vec::new());
    let copied = to_matroska(
        &data[..],
        &File::Mp4(&movie),
        &report,
        &[0],
        &mut out,
        &limits,
    );
    assert!(
        matches!(copied, Err(WriteError::Input(Error::Invalid { .. }))),
        "{copied:?}"
    );
    // Stopped once the samples passed the file's size, not after all of them.
    assert!(out.into_inner().len() < 2 * data.len());
}

#[test]
fn the_hls_copy_refuses_them_too() {
    let data = file();
    let limits = Limits::default();
    let movie = pieria_mp4::read(&data[..], &limits).unwrap();
    let mut taken = 0usize;
    let read = each_audio_packet(&data[..], &File::Mp4(&movie), 1, &limits, |p| {
        taken += p.data.len();
        Ok(ControlFlow::Continue(()))
    });
    assert!(matches!(read, Err(Error::Invalid { .. })), "{read:?}");
    assert!(taken <= data.len());
}

#[test]
fn many_slices_in_avi_are_counted_as_read_not_as_rewritten() {
    // Every picture cut into 300 slices, each after a 3-byte start code that the copy makes a
    // 4-byte length: what it hands on holds more bytes than the file, what it reads doesn't.
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files/h264-slices.avi");
    let source = std::fs::File::open(path).unwrap();
    let limits = Limits::default();
    let avi = pieria_avi::read(&source, &limits).unwrap();
    let index = pieria_avi::read_index(&source, &avi, &limits).unwrap();
    let tracks = Tracks {
        video: 0,
        audio: None,
        reorder_frames: 0,
        frame_rate: (12, 1),
        audio_samples: None,
    };
    let mut handed_on = 0usize;
    let mut frames = 0;
    each_packet(
        &source,
        &File::Avi(&avi, &index),
        &tracks,
        None,
        &limits,
        |p| {
            handed_on += p.data.len();
            frames += 1;
            Ok(ControlFlow::Continue(()))
        },
    )
    .unwrap();
    assert_eq!(frames, 24);
    assert!(handed_on > usize::try_from(source.metadata().unwrap().len()).unwrap());
}

#[test]
fn more_frames_than_the_file_has_bytes_are_refused() {
    // 30,000 empty audio samples in three fragments, in a file of 15 KB.
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files/h264-empty-samples.mp4");
    let data = std::fs::read(path).unwrap();
    let limits = Limits::default();
    let report = pieria_probe::probe(&data[..], &limits).unwrap();
    let movie = pieria_mp4::read(&data[..], &limits).unwrap();
    let mut out = Cursor::new(Vec::new());
    let copied = to_matroska(
        &data[..],
        &File::Mp4(&movie),
        &report,
        &[1],
        &mut out,
        &limits,
    );
    assert!(
        matches!(copied, Err(WriteError::Input(Error::Invalid { .. }))),
        "{copied:?}"
    );
    let mut frames = 0usize;
    let read = each_audio_packet(&data[..], &File::Mp4(&movie), 2, &limits, |_| {
        frames += 1;
        Ok(ControlFlow::Continue(()))
    });
    assert!(matches!(read, Err(Error::Invalid { .. })), "{read:?}");
    assert!(frames <= data.len());
}
