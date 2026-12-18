use super::*;

/// The frames of the committed stream `name`, superframes split, in decoding order.
fn stream_frames(name: &str) -> Vec<Vec<u8>> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files/vp9")
        .join(format!("{name}.ivf"));
    let data = std::fs::read(path).unwrap();
    let mut at = usize::from(u16::from_le_bytes([data[6], data[7]]));
    let mut out = Vec::new();
    while at + 12 <= data.len() {
        let size = u32::from_le_bytes(data[at..at + 4].try_into().unwrap()) as usize;
        let chunk = &data[at + 12..at + 12 + size];
        out.extend(frames(chunk).unwrap().into_iter().map(<[u8]>::to_vec));
        at += 12 + size;
    }
    out
}

/// Every frame header of `name`.
fn headers(name: &str) -> Vec<FrameHeader> {
    let mut s = Stream::new();
    stream_frames(name)
        .iter()
        .filter_map(|f| match s.frame(f).unwrap() {
            Some(Frame::Decode { header, .. }) => Some(*header),
            _ => None,
        })
        .collect()
}

#[test]
fn a_chunk_without_an_index_is_one_frame() {
    let chunk = [0x82, 0x49, 0x83, 0x42, 0x00];
    assert_eq!(frames(&chunk).unwrap(), vec![&chunk[..]]);
    // A last byte that looks like a marker without the index's first byte matching.
    let chunk = [1, 2, 3, 4, 0xC1];
    assert_eq!(frames(&chunk).unwrap(), vec![&chunk[..]]);
    assert!(frames(&[]).is_err());
}

#[test]
fn splits_a_superframe_by_little_endian_sizes() {
    // Two frames of 3 and 258 bytes, sizes in two bytes each.
    let mut chunk = vec![7u8; 3 + 258];
    let marker = 0xC0 | (1 << 3) | 1;
    chunk.extend([marker, 3, 0, 2, 1, marker]);
    let split = frames(&chunk).unwrap();
    assert_eq!(split.iter().map(|f| f.len()).collect::<Vec<_>>(), [3, 258]);
}

#[test]
fn refuses_an_index_whose_frames_dont_fit() {
    let marker = 0xC0 | 1;
    let mut chunk = vec![7u8; 4];
    chunk.extend([marker, 3, 2, marker]);
    assert!(frames(&chunk).is_err());
    let mut chunk = vec![7u8; 4];
    chunk.extend([marker, 0, 4, marker]);
    assert!(frames(&chunk).is_err(), "an empty frame");
}

#[test]
fn shows_an_existing_frame_from_its_slot() {
    let f = stream_frames("odd");
    let mut s = Stream::new();
    // Before any key frame, a frame shown is skipped.
    assert_eq!(s.frame(&[0x88 | 5]).unwrap(), None);
    assert_eq!(s.skipped_frames(), 1);
    let Some(Frame::Decode { decode, .. }) = s.frame(&f[0]).unwrap() else {
        panic!()
    };
    // frame_marker 2, profile 0, show_existing_frame 1, frame_to_show_map_idx 5.
    let shown = s.frame(&[0x88 | 5]).unwrap().unwrap();
    let Frame::Show { slot, stored } = shown else {
        panic!()
    };
    assert_eq!(slot, decode.slot);
    assert_eq!(stored.size, [33, 17]);
    assert_eq!(stored.bit_depth, 8);
}

#[test]
fn places_frames_in_slots_no_reference_holds() {
    let mut s = Stream::new();
    for data in stream_frames("altref") {
        let Some(Frame::Decode { header, decode }) = s.frame(&data).unwrap() else {
            panic!()
        };
        assert!(!decode.pictures.contains(&Some(decode.slot)));
        for i in 0..NUM_REF_FRAMES {
            if header.refresh_frame_flags & (1 << i) != 0 {
                assert_eq!(s.reference(i).unwrap().size, header.size);
            }
        }
    }
}

#[test]
fn a_frame_whose_header_doesnt_read_is_lost_until_the_next_key_frame() {
    let f = stream_frames("tiles");
    let mut s = Stream::new();
    s.frame(&f[0]).unwrap();
    let mut bad = f[1].clone();
    bad[0] &= 0x3F; // the frame marker
    assert!(s.frame(&bad).is_err());
    assert!(s.frame(&f[1]).is_err());
    assert_eq!(s.lost_references(), 1);
    s.frame(&f[0]).unwrap();
    assert!(s.frame(&f[1]).unwrap().is_some());
}

#[test]
fn a_damaged_frame_empties_the_slots_it_would_have_refreshed() {
    let f = stream_frames("tiles");
    let header = match Stream::new().frame(&f[0]).unwrap() {
        Some(Frame::Decode { header, .. }) => header,
        _ => panic!(),
    };
    let start = header.uncompressed_size as usize;
    let tiles = start + usize::from(header.compressed_size);
    let mut marker = f[0].clone();
    marker[start] = 0xFF; // the compressed header's marker bit
    let mut padding = f[0].clone();
    padding[tiles - 1] |= 1; // the compressed header's last padding bit
    let mut tile = f[0].clone();
    tile[tiles..tiles + 4].copy_from_slice(&[0xFF; 4]); // a tile size past the end
    let cut = f[0][..start + 1].to_vec();
    for bad in [marker, padding, tile, cut] {
        let mut s = Stream::new();
        s.frame(&f[0]).unwrap();
        // The key frame refreshes every slot; damaged, it leaves them all empty.
        assert!(s.frame(&bad).is_err());
        assert!((0..NUM_REF_FRAMES).all(|i| s.reference(i).is_none()));
        assert!(
            s.frame(&f[1]).is_err(),
            "an inter frame naming an emptied slot"
        );
        assert_eq!(s.lost_references(), 1);
        // A key frame fills them again.
        s.frame(&f[0]).unwrap();
        assert!(s.frame(&f[1]).unwrap().is_some());
        assert_eq!(s.lost_references(), 1);
    }
}

#[test]
fn model_of_the_reference_slots_matches_frame_by_frame() {
    for name in ["altref", "ten-bit", "segments", "resilient", "tiles", "odd"] {
        let mut s = Stream::new();
        let mut model: [Option<u8>; NUM_REF_FRAMES] = [None; NUM_REF_FRAMES];
        let mut seen_flags = Vec::new();
        for data in stream_frames(name) {
            let Some(Frame::Decode { header, decode }) = s.frame(&data).unwrap() else {
                panic!()
            };
            assert_eq!(decode.pictures, model, "{name}");
            for (i, m) in model.iter_mut().enumerate() {
                if (header.refresh_frame_flags >> i) & 1 == 1 {
                    *m = Some(decode.slot);
                }
            }
            seen_flags.push(header.refresh_frame_flags);
        }
        assert!(seen_flags.iter().any(|f| f.reverse_bits() != *f), "{name}");
    }
}

mod craft;
mod crafted;

#[test]
fn keeps_loop_filter_deltas_and_segment_features_frames_dont_code() {
    let hs = headers("segments");
    let mut last_data = None;
    let mut kept = 0;
    for h in &hs {
        assert_eq!(h.loop_filter.ref_deltas, [1, 0, -1, -1]);
        if h.segmentation.update_data {
            last_data = Some(h.segmentation.feature_data);
        } else if h.segmentation.enabled {
            assert_eq!(Some(h.segmentation.feature_data), last_data);
            kept += 1;
        }
    }
    assert!(kept > 0);
}

#[test]
fn reads_the_compressed_headers_modes() {
    assert!(headers("lossless").iter().all(|h| h.tx_mode == 0));
    let altref = headers("altref");
    assert!(altref.iter().any(|h| h.reference_mode != 0));
    assert!(
        altref
            .iter()
            .filter(|h| h.intra())
            .all(|h| h.reference_mode == 0)
    );
    assert!(headers("odd").iter().any(|h| h.tx_mode != 0));
}

#[test]
fn an_error_resilient_frame_starts_from_past_independence() {
    for h in headers("resilient") {
        assert!(h.error_resilient_mode && h.frame_parallel_decoding_mode);
        assert_eq!(h.ref_frame_sign_bias, [false; 4]);
        assert_eq!(h.frame_context_idx, 0);
    }
}

#[test]
fn looks_up_quantizers_by_bit_depth() {
    assert_eq!((dc_q(8, 0), ac_q(8, 0)), (Some(4), Some(4)));
    assert_eq!((dc_q(8, 255), ac_q(8, 255)), (Some(1336), Some(1828)));
    assert_eq!((dc_q(8, 300), ac_q(8, -5)), (Some(1336), Some(4)));
    assert_eq!((dc_q(10, 255), ac_q(10, 255)), (Some(5347), Some(7312)));
    assert_eq!((dc_q(8, 100), ac_q(8, 100)), (Some(93), Some(112)));
    assert_eq!(dc_q(12, 0), None);
}

/// A header with `level`, its deltas and one segment's features.
fn with_filter(level: u8, delta: bool, abs: bool, alt_q: i16, alt_l: i16) -> FrameHeader {
    let mut h = headers("odd").remove(0);
    h.loop_filter = LoopFilter {
        level,
        sharpness: 0,
        delta_enabled: delta,
        delta_update: false,
        ref_deltas: [1, 0, -1, -1],
        mode_deltas: [0, 2],
    };
    h.quantization.base_q_idx = 100;
    h.segmentation.enabled = true;
    h.segmentation.abs_or_delta_update = abs;
    h.segmentation.feature_enabled[3][SEG_LVL_ALT_Q] = true;
    h.segmentation.feature_enabled[3][SEG_LVL_ALT_L] = true;
    h.segmentation.feature_data[3][SEG_LVL_ALT_Q] = alt_q;
    h.segmentation.feature_data[3][SEG_LVL_ALT_L] = alt_l;
    h
}

#[test]
fn gives_each_segments_quantizer_index() {
    let h = with_filter(10, false, false, -120, 0);
    assert_eq!(segment_qindex(&h, 0), 100);
    assert_eq!(segment_qindex(&h, 3), 0, "100 - 120, clipped");
    let h = with_filter(10, false, true, 40, 0);
    assert_eq!(segment_qindex(&h, 3), 40);
    let mut h = with_filter(10, false, false, 40, 0);
    h.segmentation.enabled = false;
    assert_eq!(segment_qindex(&h, 3), 100);
}

#[test]
fn gives_each_segments_loop_filter_levels() {
    let h = with_filter(10, false, false, 0, 5);
    assert_eq!(filter_levels(&h, 0), [[10; 2]; 4]);
    assert_eq!(filter_levels(&h, 3), [[15; 2]; 4]);
    // Deltas, shifted by one at levels from 32.
    let h = with_filter(40, true, false, 0, 0);
    assert_eq!(
        filter_levels(&h, 0),
        [[42, 40], [40, 44], [38, 42], [38, 42]]
    );
    let h = with_filter(10, true, true, 0, 70);
    assert_eq!(filter_levels(&h, 3)[1], [63, 63]);
    let h = with_filter(0, true, true, 0, 30);
    assert_eq!(filter_levels(&h, 3), [[0; 2]; 4]);
}

#[test]
fn colour_spaces_are_h273_matrices_with_the_rest_from_outside() {
    let config = |color_space, color_range| ColorConfig {
        bit_depth: 10,
        color_space,
        color_range,
        subsampling: [true, true],
    };
    // 7.2.2's colour spaces in order: CS_UNKNOWN and CS_RESERVED take the matrix from outside,
    // as BT.2020's does its constant luminance.
    let matrices = |outside| (0..8).map(move |cs| config(cs, false).colour(outside).matrix);
    let want = [2, 6, 1, 6, 7, 9, 2, 0];
    assert!(matrices(None).eq(want));
    let want = [5, 6, 1, 6, 7, 9, 5, 0];
    assert!(matrices(Some([1, 1, 5])).eq(want));
    let want = [10, 6, 1, 6, 7, 10, 10, 0];
    assert!(matrices(Some([9, 18, 10])).eq(want));
    // The primaries and transfer are only ever from outside; the range only ever the frame's.
    let c = config(5, true).colour(Some([9, 16, 9]));
    assert_eq!((c.primaries, c.transfer, c.full_range), (9, 16, true));
    let c = config(2, false).colour(None);
    assert_eq!((c.primaries, c.transfer, c.full_range), (2, 2, false));
}
