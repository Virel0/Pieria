//! A file whose index points every sample at the same bytes, each sample all of its media data,
//! is refused before a copy writes more than the file holds, by the HLS copy and the Matroska
//! copy alike. Copied as the index says, its 11 KB would make 1.2 MB, and a larger file of the
//! same kind, its index a few bytes a sample, far more.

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
use pieria_remux::{File, each_audio_packet, to_matroska};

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
