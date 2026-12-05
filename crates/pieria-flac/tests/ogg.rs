//! Decodes the FLAC-in-Ogg file `pieria-ogg`'s `tests/files/make.sh` made with ffmpeg, checking
//! its audio against ffmpeg's decode of it (its STREAMINFO holds no MD5), and the sample count
//! against ffprobe's.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::ops::ControlFlow;
use std::path::Path;

use pieria_core::{Limits, Threads};
use pieria_flac::{BlockMd5, Md5, Md5Check, each_ogg_block};

fn file() -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../pieria-ogg/tests/files/flac.oga");
    std::fs::read(path).unwrap()
}

#[test]
fn decodes_flac_in_ogg_as_ffmpeg_does() {
    let data = file();
    let mut blocks = 0;
    let mut md5 = Md5::new();
    let done = each_ogg_block(
        &data[..],
        &Limits::default(),
        true,
        Threads::default(),
        |block| {
            assert_eq!(
                (block.channels, block.bits_per_sample, block.sample_rate),
                (1, 16, 48_000)
            );
            block.update_md5(&mut md5);
            blocks += 1;
            Ok(ControlFlow::Continue(()))
        },
    )
    .unwrap();
    // ffprobe: 15 packets, duration_ts 14400.
    assert_eq!((blocks, done.samples, done.skipped), (15, 14_400, 0));
    assert_eq!(done.md5, Md5Check::NotStored);
    // The MD5 of `ffmpeg -i flac.oga -f s16le -`, the same bytes for 16-bit mono.
    let want = "6387285437a505fc227ff9e1ee993ccf";
    let got: String = md5.finish().iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(got, want);
}

#[test]
fn a_damaged_page_is_skipped_and_stopping_leaves_the_md5_unchecked() {
    let data = file();
    let done = each_ogg_block(
        &data[..],
        &Limits::default(),
        true,
        Threads::default(),
        |_| Ok(ControlFlow::Break(())),
    )
    .unwrap();
    assert_eq!((done.samples, done.md5), (1024, Md5Check::NotChecked));
    // A byte changed inside a page fails its CRC, so the page is skipped and counted, with the
    // frame on it.
    let mut damaged = data.clone();
    let at = data.len() / 2;
    damaged[at] ^= 0x40;
    let done = each_ogg_block(
        &damaged[..],
        &Limits::default(),
        false,
        Threads::default(),
        |_| Ok(ControlFlow::Continue(())),
    )
    .unwrap();
    assert!(done.skipped > 0 && done.samples < 14_400);
}

#[test]
fn any_number_of_threads_gives_the_same_audio() {
    let data = file();
    let mut first = None;
    for threads in [1, 2, 5, 16] {
        let mut md5 = Md5::new();
        let mut blocks = 0;
        each_ogg_block(
            &data[..],
            &Limits::default(),
            false,
            Threads::new(threads),
            |block| {
                block.update_md5(&mut md5);
                blocks += 1;
                Ok(ControlFlow::Continue(()))
            },
        )
        .unwrap();
        let digest = (md5.finish(), blocks);
        assert_eq!(*first.get_or_insert(digest), digest, "{threads} threads");
    }
}
