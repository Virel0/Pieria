use pieria_core::Limits;
use pieria_headers::av1::{FrameType, Stream as Reader, parse_sequence};

use super::{Stream, fits_one_tile, frame, kind, obu, sequence_header};

fn unit(stream: &Stream, q: u8, tile: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    obu(kind::TEMPORAL_DELIMITER, &[], &mut out);
    obu(kind::SEQUENCE_HEADER, &sequence_header(stream), &mut out);
    obu(kind::FRAME, &frame(stream, q, tile), &mut out);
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
        let seq = parse_sequence(&sequence_header(&stream)).unwrap();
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
        assert_eq!(seq.operating_points[0].seq_level_idx, 31);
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
}
