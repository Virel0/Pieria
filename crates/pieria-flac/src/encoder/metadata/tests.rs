use super::*;
use pieria_headers::flac::{blocks, parse_header, parse_stream_info};

fn info() -> StreamInfo {
    StreamInfo {
        min_block_size: 4096,
        max_block_size: 4096,
        min_frame_size: Some(14),
        max_frame_size: Some(0xAB_CDEF),
        sample_rate: 96_000,
        channels: 6,
        bits_per_sample: 24,
        total_samples: Some(0xF_FFFF_FFFF),
        md5: *b"0123456789abcdef",
    }
}

#[test]
fn stream_info_reads_back() {
    assert_eq!(
        parse_stream_info(&stream_info_block(&info())).unwrap(),
        info()
    );
    // RFC 9639, appendix D.1's STREAMINFO.
    let d1 = StreamInfo {
        min_block_size: 4096,
        max_block_size: 4096,
        min_frame_size: Some(15),
        max_frame_size: Some(15),
        sample_rate: 44_100,
        channels: 2,
        bits_per_sample: 16,
        total_samples: Some(1),
        md5: [
            0x3e, 0x84, 0xb4, 0x18, 0x07, 0xdc, 0x69, 0x03, 0x07, 0x58, 0x6a, 0x3d, 0xad, 0x1a,
            0x2e, 0x0f,
        ],
    };
    assert_eq!(stream_info_block(&d1), crate::testing::D1[8..42]);
}

#[test]
fn what_stream_info_cant_hold_is_written_as_unknown() {
    let mut big = info();
    big.total_samples = Some(1 << 36);
    big.max_frame_size = Some(1 << 24);
    big.min_frame_size = None;
    let back = parse_stream_info(&stream_info_block(&big)).unwrap();
    assert_eq!(back.total_samples, None);
    assert_eq!((back.min_frame_size, back.max_frame_size), (None, None));
}

#[test]
fn codec_private_is_the_marker_and_a_last_stream_info() {
    let data = codec_private(&info());
    assert_eq!(data.len(), 42);
    assert_eq!(data[4], 0x80);
    assert_eq!(parse_header(&data).unwrap(), info());
}

#[test]
fn a_file_header_lists_tags_and_padding() {
    let tags = [("TITLE", "Ünïcode tïtle"), ("ARTIST", "alice"), ("X", "")];
    let data = file_header(&info(), &tags, 100).unwrap();
    assert_eq!(&data[..4], b"fLaC");
    let found: Vec<_> = blocks(&data[4..]).map(Result::unwrap).collect();
    let kinds: Vec<(u8, bool)> = found.iter().map(|b| (b.kind, b.last)).collect();
    assert_eq!(kinds, [(0, false), (4, false), (1, true)]);
    assert_eq!(found[2].data, [0; 100]);
    let mut comment = Vec::new();
    comment.extend(6u32.to_le_bytes());
    comment.extend(b"Pieria");
    comment.extend(3u32.to_le_bytes());
    for tag in ["TITLE=Ünïcode tïtle", "ARTIST=alice", "X="] {
        comment.extend((tag.len() as u32).to_le_bytes());
        comment.extend(tag.as_bytes());
    }
    assert_eq!(found[1].data, comment);
    // STREAMINFO is where the encoder's final one is written.
    let at = STREAMINFO_AT as usize;
    assert_eq!(data[at..at + 34], stream_info_block(&info()));
}

#[test]
fn without_tags_or_padding_stream_info_is_last() {
    let data = file_header(&info(), &[], 0).unwrap();
    assert_eq!(data, codec_private(&info()));
    let data = file_header(&info(), &[("A", "b")], 0).unwrap();
    let kinds: Vec<_> = blocks(&data[4..]).map(|b| b.unwrap().last).collect();
    assert_eq!(kinds, [false, true]);
}

#[test]
fn tag_names_out_of_shape_and_blocks_too_large_are_refused() {
    for name in ["", "A=B", "TAB\t", "É", "~"] {
        assert!(
            file_header(&info(), &[("OK", "x"), (name, "x")], 0).is_err(),
            "{name:?}"
        );
    }
    let huge = "x".repeat(1 << 24);
    assert!(file_header(&info(), &[("BIG", &huge)], 0).is_err());
    assert!(file_header(&info(), &[], 1 << 24).is_err());
    assert!(file_header(&info(), &[], (1 << 24) - 1).is_ok());
}
