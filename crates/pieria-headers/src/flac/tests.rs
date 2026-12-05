use super::*;
use crate::test_bits::pack;

/// STREAMINFO for 4096-sample blocks, frames of 14 to 9000 bytes, 96 kHz stereo at 24 bits,
/// 96000 samples, and an MD5 of 0x11 bytes.
fn stream_info() -> Vec<u8> {
    let mut b = pack(&[
        (4096, 16),
        (4096, 16),
        (14, 24),
        (9000, 24),
        (96_000, 20),
        (1, 3),
        (23, 5),
        (96_000, 36),
    ]);
    b.extend_from_slice(&[0x11; 16]);
    b
}

/// A metadata block header and its contents.
fn block(kind: u8, last: bool, contents: &[u8]) -> Vec<u8> {
    let length = u32::try_from(contents.len()).unwrap().to_be_bytes();
    let mut b = vec![
        kind | if last { 0x80 } else { 0 },
        length[1],
        length[2],
        length[3],
    ];
    b.extend_from_slice(contents);
    b
}

#[test]
fn reads_stream_info() {
    let s = parse_stream_info(&stream_info()).unwrap();
    assert_eq!((s.min_block_size, s.max_block_size), (4096, 4096));
    assert_eq!((s.min_frame_size, s.max_frame_size), (Some(14), Some(9000)));
    assert_eq!(
        (s.sample_rate, s.channels, s.bits_per_sample),
        (96_000, 2, 24)
    );
    assert_eq!((s.total_samples, s.md5), (Some(96_000), [0x11; 16]));
}

#[test]
fn reads_a_stream_start_and_a_dfla_box() {
    let mut start = MARKER.to_vec();
    start.extend(block(STREAMINFO, false, &stream_info()));
    start.extend(block(4, false, b"vendor"));
    start.extend(block(1, true, &[0; 8]));
    let s = parse_header(&start).unwrap();
    assert_eq!(s.sample_rate, 96_000);
    let kinds: Vec<_> = blocks(&start[4..]).map(|b| b.unwrap().kind).collect();
    assert_eq!(kinds, [0, 4, 1]);

    let mut dfla = vec![0; 4];
    dfla.extend_from_slice(&start[4..]);
    assert_eq!(parse_dfla(&dfla), Ok(s));
    dfla[0] = 1;
    assert!(matches!(parse_dfla(&dfla), Err(Error::Unsupported { .. })));
}

#[test]
fn stops_at_the_last_block_and_reports_unknowns() {
    let mut data = block(STREAMINFO, true, &stream_info());
    data.extend_from_slice(b"audio frames follow");
    assert_eq!(blocks(&data).count(), 1);
    let mut unknown = stream_info();
    unknown[4..10].fill(0);
    unknown[13] &= 0xF0;
    unknown[14..18].fill(0);
    let s = parse_stream_info(&unknown).unwrap();
    assert_eq!(
        (s.min_frame_size, s.max_frame_size, s.total_samples),
        (None, None, None)
    );
}

#[test]
fn refuses_what_the_specification_forbids() {
    let mut small = stream_info();
    small[0..2].copy_from_slice(&15u16.to_be_bytes());
    assert!(
        parse_stream_info(&small).is_err(),
        "a block under 16 samples"
    );
    assert!(parse_stream_info(&stream_info()[..33]).is_err());
    let mut start = MARKER.to_vec();
    start.extend(block(4, true, b"vendor"));
    assert!(parse_header(&start).is_err(), "STREAMINFO not first");
    assert!(
        parse_header(&block(STREAMINFO, true, &stream_info())).is_err(),
        "no marker"
    );
    let forbidden = block(127, true, &[]);
    assert!(blocks(&forbidden).next().unwrap().is_err());
    let mut cut = block(STREAMINFO, true, &stream_info());
    cut.pop();
    assert!(
        blocks(&cut).next().unwrap().is_err(),
        "a block past the end"
    );
}
