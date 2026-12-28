#![allow(clippy::unwrap_used, reason = "a test stops at the first surprise")]

use pieria_core::{Error, Limits};

use super::*;
use crate::testing::{PACKET, audio, data, file, header, times, video};

fn read_all(bytes: &[u8]) -> Result<Asf, Error> {
    read(bytes, &Limits::default())
}

#[test]
fn a_file_gives_its_times_and_streams() {
    let asf = read_all(&file(&[video(1, *b"WMV2", &[1, 2]), audio(2)], &[])).unwrap();
    assert_eq!(asf.file.preroll_ms, 3100);
    assert_eq!(asf.file.duration_ms(None), Some(1000));
    assert_eq!(asf.streams.len(), 2);
    let Format::Video(b) = &asf.streams[0].format else {
        unreachable!("the first stream is video");
    };
    assert_eq!((b.width, b.height, b.compression), (64, 48, *b"WMV2"));
    assert_eq!(b.extra, [1, 2]);
    let Format::Audio(w) = &asf.streams[1].format else {
        unreachable!("the second stream is audio");
    };
    assert_eq!((w.format_tag, w.samples_per_sec), (1, 8000));
}

#[test]
fn a_file_that_isnt_asf_is_refused() {
    let mut bytes = file(&[audio(1)], &[]);
    bytes[0] ^= 1;
    assert!(matches!(read_all(&bytes), Err(Error::Unsupported { .. })));
    assert!(matches!(read_all(&[]), Err(Error::Truncated { .. })));
}

#[test]
fn a_header_without_the_files_times_is_refused() {
    let bytes = [header(&[audio(1)]), data(&[])].concat();
    assert!(matches!(read_all(&bytes), Err(Error::Invalid { .. })));
}

#[test]
fn packets_of_no_size_or_of_several_are_refused() {
    let with = |sizes| [header(&[times(0, 1000, 2, sizes)]), data(&[])].concat();
    assert!(matches!(
        read_all(&with((0, 0))),
        Err(Error::Invalid { .. })
    ));
    assert!(matches!(
        read_all(&with((100, 200))),
        Err(Error::Unsupported { .. })
    ));
}

#[test]
fn an_object_before_the_data_is_refused() {
    let whole = file(&[audio(1)], &[]);
    let at = header(&[times(0, 1000, 2, (PACKET as u32, PACKET as u32)), audio(1)]).len();
    let mut bytes = whole.clone();
    bytes[at] ^= 1;
    assert!(read_all(&whole).is_ok());
    assert!(matches!(
        read_all(&bytes),
        Err(Error::Unsupported { at: found, .. }) if found == at as u64
    ));
}

#[test]
fn a_header_larger_than_the_limits_is_refused() {
    let limits = Limits {
        max_allocation: 100,
        ..Limits::default()
    };
    let bytes = file(&[audio(1)], &[]);
    assert!(matches!(
        read(bytes.as_slice(), &limits),
        Err(Error::TooLarge { .. })
    ));
}
