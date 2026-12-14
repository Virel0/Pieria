use pieria_core::Limits;
use pieria_headers::av1::{FrameType, Stream as Reader, parse_sequence};

use crate::tools::{Filters, Tools};

use super::{Stream, fits_one_tile, frame, kind, level, max_frame_bytes, obu, sequence_header};

fn unit(stream: &Stream, q: u8, tile: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    obu(kind::TEMPORAL_DELIMITER, &[], &mut out);
    obu(
        kind::SEQUENCE_HEADER,
        &sequence_header(stream, Tools::NONE),
        &mut out,
    );
    obu(
        kind::FRAME,
        &frame(stream, q, &Filters::default(), tile),
        &mut out,
    );
    out
}

#[test]
fn the_sequence_header_reads_back_as_written() {
    for (width, height, bit_depth) in [(64, 36, 8), (45, 31, 10), (1920, 1080, 8), (1, 1, 8)] {
        let stream = Stream {
            width,
            height,
            bit_depth,
        };
        let seq = parse_sequence(&sequence_header(&stream, Tools::NONE)).unwrap();
        assert_eq!(seq.seq_profile, 0);
        assert!(!seq.still_picture && !seq.reduced_still_picture_header);
        assert_eq!(u32::from(seq.max_frame_width_minus_1) + 1, width);
        assert_eq!(u32::from(seq.max_frame_height_minus_1) + 1, height);
        assert_eq!(seq.color_config.high_bitdepth, bit_depth == 10);
        assert!(seq.color_config.subsampling_x && seq.color_config.subsampling_y);
        assert!(!seq.use_128x128_superblock && !seq.enable_filter_intra);
        assert!(!seq.enable_intra_edge_filter && !seq.enable_order_hint);
        assert!(!seq.enable_cdef && !seq.enable_restoration && !seq.enable_superres);
        assert!(!seq.film_grain_params_present);
        assert_eq!(seq.operating_points.len(), 1);
        assert_eq!(
            u32::from(seq.operating_points[0].seq_level_idx),
            level(width, height)
        );
        assert_eq!(seq.operating_points[0].seq_tier, 0);
    }
}

#[test]
fn a_key_frame_reads_back_with_its_one_tile() {
    for (width, height) in [
        (64, 36),
        (45, 31),
        (1920, 1080),
        (4096, 2304),
        (8, 8),
        (200, 3000),
    ] {
        let stream = Stream {
            width,
            height,
            bit_depth: 8,
        };
        let tile = [0x5a, 0x80];
        let data = unit(&stream, 100, &tile);
        let frames = Reader::new()
            .temporal_unit(&data, &Limits::default())
            .unwrap();
        assert_eq!(frames.len(), 1);
        let h = &frames[0].header;
        assert_eq!(h.frame_type, FrameType::Key);
        assert!(h.show_frame && !h.disable_cdf_update && h.disable_frame_end_update_cdf);
        assert_eq!((h.size.frame_width, h.size.frame_height), (width, height));
        assert_eq!(h.quantization.base_q_idx, 100);
        assert_eq!(h.tx_mode, 1);
        assert!(!h.reduced_tx_set && !h.segmentation.segmentation_enabled);
        assert_eq!(h.loop_filter.loop_filter_level, [0; 4]);
        assert_eq!((h.tile_info.tile_cols, h.tile_info.tile_rows), (1, 1));
        let tiles = &frames[0].tiles;
        assert_eq!(tiles.len(), 1);
        assert_eq!(
            &data[tiles[0].offset..tiles[0].offset + tiles[0].size],
            &tile
        );
    }
}

#[test]
fn one_tile_holds_frames_up_to_the_tile_limits() {
    assert!(fits_one_tile(4096, 2304));
    assert!(fits_one_tile(1920, 1080));
    assert!(!fits_one_tile(4097, 16));
    assert!(!fits_one_tile(4096, 2305));
    // The limits count whole superblocks: 63 × 37 = 2331 of them is past 2304, though
    // 4000 × 2359 samples is under 4096 × 2304.
    assert!(!fits_one_tile(4000, 2359));
    assert!(!fits_one_tile(200, 47_185));
}

#[test]
fn every_frame_one_tile_holds_reads_back_as_one_tile() {
    // Around the limits, in samples and in superblocks: the header must never derive a second
    // tile row or column that the frame doesn't carry.
    let mut checked = 0;
    for width in [1, 63, 64, 65, 2000, 3968, 3969, 4000, 4032, 4096, 4097] {
        for height in [1, 64, 65, 2304, 2305, 2359, 2368, 2369, 4700, 47_185] {
            if !fits_one_tile(width, height) {
                continue;
            }
            let stream = Stream {
                width,
                height,
                bit_depth: 8,
            };
            let data = unit(&stream, 100, &[0x80]);
            let frames = Reader::new()
                .temporal_unit(&data, &Limits::default())
                .unwrap();
            let tiles = &frames[0].header.tile_info;
            assert_eq!(
                (tiles.tile_cols, tiles.tile_rows),
                (1, 1),
                "{width} x {height}"
            );
            checked += 1;
        }
    }
    assert!(checked > 30, "{checked}");
}

#[test]
fn the_level_is_the_smallest_whose_picture_limits_hold() {
    // Annex A: 2.0 to 426 x 240 and beyond, 4.0 for 1080p, 5.0 for 2160p, 6.0 past 8912896
    // samples; under 16 samples on a side no level applies.
    assert_eq!(level(64, 36), 0);
    assert_eq!(level(64, 15), 31);
    assert_eq!(level(64, 64), 0);
    assert_eq!(level(426, 240), 0);
    assert_eq!(level(2048, 72), 0);
    assert_eq!(level(2049, 72), 1);
    assert_eq!(level(16, 1153), 1);
    assert_eq!(level(1280, 720), 5);
    assert_eq!(level(1920, 1080), 8);
    assert_eq!(level(3840, 2160), 12);
    assert_eq!(level(4096, 2304), 16);
    assert_eq!(level(15, 100), 31);
}

#[test]
fn a_frame_may_take_up_to_1_25_times_its_uncompressed_size_plus_128() {
    // UnCompressedSize of 64 x 48 in the Main profile is 64 · 48 · 15 / 8 = 5760 bytes; a
    // ratio of 0.8 allows 7200, and CompressedSize leaves out 128.
    assert_eq!(max_frame_bytes(64, 48), 7328);
    assert_eq!(max_frame_bytes(1, 1), 129);
    assert_eq!(
        max_frame_bytes(4096, 2304),
        128 + 4096 * 2304 * 15 / 8 * 5 / 4
    );
}
