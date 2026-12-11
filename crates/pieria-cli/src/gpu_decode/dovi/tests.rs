use std::ffi::OsString;

use pieria_headers::dolby_vision::rpu::{
    Coef, Dm, Frame, Piece, Prediction, Rpu as Written, Sequence, Tail,
};
use pieria_headers::nal;

use super::Rpu;
use crate::gpu_decode::options::options;
use crate::gpu_decode::process::Stream;
use pieria_gpu::picture::{Colour, Matrix, Siting, Transfer};
use pieria_headers::Colour as Described;

/// A profile 5 RPU NAL unit whose luma piece is the identity plus `offset` sixteenths.
fn rpu_unit(offset: u64, max_pq: u16) -> Vec<u8> {
    let one = |frac| {
        vec![Piece::Polynomial {
            order_minus1: 0,
            coefs: vec![Coef { int: 0, frac }, Coef { int: 1, frac: 0 }],
        }]
    };
    let written = Written {
        rpu_format: 0,
        vdr_rpu_profile: 0,
        vdr_rpu_level: 0,
        sequence: Some(Sequence {
            chroma_resampling_explicit_filter: false,
            coefficient_data_type: 0,
            coefficient_log2_denom: 23,
            vdr_rpu_normalized_idc: 1,
            bl_video_full_range: true,
            bl_bit_depth_minus8: 2,
            el_bit_depth_minus8: 2,
            vdr_bit_depth_minus8: 4,
            spatial_resampling_filter: false,
            reserved_zero_3bits: 0,
            el_spatial_resampling_filter: false,
            disable_residual: true,
        }),
        prediction: Prediction::Sent(Box::new(Frame {
            vdr_rpu_id: 0,
            mapping_color_space: 0,
            mapping_chroma_format_idc: 0,
            pivots: [vec![0, 1023], vec![0, 1023], vec![0, 1023]],
            nlq_header: None,
            pieces: [one(offset << 19), one(0), one(0)],
            nlq: None,
        })),
        dm: Some(Dm {
            affected_dm_metadata_id: 0,
            current_dm_metadata_id: 0,
            scene_refresh_flag: 1,
            ycc_to_rgb: [8192, 0, 0, 0, 8192, 0, 0, 0, 8192],
            ycc_to_rgb_offset: [0; 3],
            rgb_to_lms: [7222, 8771, 390, 2654, 12430, 1300, 0, 422, 15962],
            signal_eotf: 65_535,
            signal_eotf_params: [0, 0],
            signal_eotf_param2: 0,
            signal_bit_depth: 12,
            signal_color_space: 2,
            signal_chroma_format: 0,
            signal_full_range_flag: 1,
            source_min_pq: 0,
            source_max_pq: max_pq,
            source_diagonal: 42,
            ext_blocks: Vec::new(),
        }),
        tail: Tail::default(),
    };
    let mut unit = vec![0x7C, 0x01];
    unit.extend(nal::emulation_prevented(&written.write(None).unwrap()));
    unit
}

/// A trailing picture's slice, the picture's first or not.
fn slice(first: bool) -> Vec<u8> {
    vec![0x02, 0x01, if first { 0x80 } else { 0x00 }]
}

#[test]
fn rpus_are_kept_by_access_unit_and_given_once() {
    let mut rpu = Rpu::new();
    let mut given = rpu.reshaping();
    assert_eq!(
        rpu.see(&[0x40, 0x01, 0x0C], None).unwrap(),
        (None, true),
        "a VPS before any picture"
    );
    assert_eq!(rpu.see(&slice(true), None).unwrap(), (Some(1), true));
    assert_eq!(rpu.see(&slice(false), None).unwrap(), (Some(1), true));
    assert_eq!(rpu.see(&rpu_unit(1, 3079), None).unwrap(), (Some(1), false));
    assert_eq!(
        rpu.see(&[0x7E, 0x01, 0x00], None).unwrap(),
        (Some(1), false),
        "an enhancement layer unit"
    );
    assert_eq!(rpu.see(&slice(true), None).unwrap(), (Some(2), true));
    assert_eq!(rpu.see(&rpu_unit(2, 4095), None).unwrap(), (Some(2), false));
    // The first RPU's mastering display is the stream's.
    let m = rpu.mastering.unwrap();
    assert!((m.peak - 1000.6).abs() < 0.1, "{}", m.peak);
    // Asked for in another order, each once.
    let second = given.step(Some(2)).unwrap();
    let first = given.step(Some(1)).unwrap();
    assert_eq!(first.composer.luma(0), 256);
    assert_eq!(second.composer.luma(0), 512);
    assert!(given.step(Some(1)).is_err());
    assert!(given.step(Some(3)).is_err());
}

#[test]
fn a_files_frames_tag_their_rpus() {
    let mut rpu = Rpu::new();
    let mut given = rpu.reshaping();
    assert_eq!(rpu.see(&slice(true), Some(40)).unwrap(), (Some(40), true));
    assert_eq!(
        rpu.see(&rpu_unit(3, 3079), Some(40)).unwrap(),
        (Some(40), false)
    );
    assert_eq!(given.step(Some(40)).unwrap().composer.luma(0), 768);
}

#[test]
fn bad_or_unclaimed_rpus_stop_the_decode() {
    let mut rpu = Rpu::new();
    let mut broken = rpu_unit(0, 3079);
    let last = broken.len() - 2;
    broken[last] ^= 0x10;
    assert_eq!(rpu.see(&broken, None).err().map(|f| f.code), Some(5));
    let mut rpu = Rpu::new();
    for _ in 0..super::MAX_WAITING {
        rpu.see(&slice(true), None).unwrap();
        rpu.see(&rpu_unit(0, 3079), None).unwrap();
    }
    rpu.see(&slice(true), None).unwrap();
    assert_eq!(
        rpu.see(&rpu_unit(0, 3079), None).err().map(|f| f.code),
        Some(5)
    );
}

fn args(text: &str) -> Vec<OsString> {
    text.split_whitespace().map(OsString::from).collect()
}

#[test]
fn the_option_asks_for_profile_5_only() {
    let o = options(&args("in.h265 -o out.yuv --dolby-vision 5")).unwrap();
    assert!(o.wanted.dolby_vision && o.wanted.any());
    for bad in [
        "--dolby-vision 8",
        "--dolby-vision 5 --api vaapi",
        "--dolby-vision",
    ] {
        assert!(
            options(&args(&format!("in.h265 -o out.yuv {bad}"))).is_none(),
            "{bad}"
        );
    }
}

/// Whatever the base layer's VUI says, the picture shader takes the pass's output as
/// narrow-range PQ with chroma at location 0, and tone-maps it as PQ.
#[test]
fn processing_takes_the_pass_output_as_hdr10() {
    let mut stream = Stream {
        sequence: true,
        siting: 2,
        ..Stream::default()
    };
    stream.light.mastering_peak = Some(1000.0);
    let o = options(&args("in.h265 -o out.yuv --dolby-vision 5 --tonemap sdr")).unwrap();
    let p = stream.process(&o.wanted).unwrap().unwrap();
    assert_eq!((p.input_siting, p.input_full_range), (Siting::Left, false));
    assert!(matches!(
        p.colour,
        Colour::ToneMap {
            transfer: Transfer::Pq,
            ..
        }
    ));
    let o = options(&args("in.h265 -o out.yuv --dolby-vision 5")).unwrap();
    let p = stream.process(&o.wanted).unwrap().unwrap();
    assert_eq!(p.colour, Colour::Keep);
    assert_eq!(
        (p.output_siting, p.output_full_range),
        (Siting::Left, false)
    );
}

/// A profile 5 stream whose base layer's VUI says nothing of its colour (as a real one's
/// doesn't): what is burned in goes in as onto PQ, at BT.2408's 203 cd/m2, and `--matrix`
/// converts from BT.2020, as the pass's output is BT.2020 PQ whatever the VUI says.
#[test]
fn burn_in_and_matrix_take_the_pass_output_as_bt2020_pq() {
    let unsaid = Described {
        primaries: 2,
        transfer: 2,
        matrix: 2,
        full_range: true,
    };
    let stream = Stream {
        sequence: true,
        colour: Some(unsaid),
        siting: 2,
        height: 2160,
        ..Stream::default()
    };
    let mut burn = options(&args("in.h265 -o out.yuv --dolby-vision 5"))
        .unwrap()
        .wanted;
    burn.burn = true;
    let p = stream.process(&burn).unwrap().unwrap();
    assert_eq!(p.burn_in_hdr, Some(Transfer::Pq));
    assert_eq!((p.input_full_range, p.input_siting), (false, Siting::Left));
    let o = options(&args("in.h265 -o out.yuv --dolby-vision 5 --matrix bt709")).unwrap();
    let p = stream.process(&o.wanted).unwrap().unwrap();
    assert_eq!(
        p.colour,
        Colour::Matrix {
            from: Matrix::Bt2020,
            to: Matrix::Bt709
        }
    );
}

#[test]
fn a_second_rpu_for_an_access_unit_is_refused() {
    let mut rpu = Rpu::new();
    rpu.see(&slice(true), None).unwrap();
    rpu.see(&rpu_unit(0, 3079), None).unwrap();
    assert_eq!(
        rpu.see(&rpu_unit(1, 3079), None).err().map(|f| f.code),
        Some(5)
    );
}

/// A picture can wait while many later ones come out before it (a high order count, with no
/// latency limit): its RPU waits as long as it takes.
#[test]
fn an_rpu_waits_through_deep_reordering() {
    let mut rpu = Rpu::new();
    let mut given = rpu.reshaping();
    for _ in 1..=50 {
        rpu.see(&slice(true), None).unwrap();
        rpu.see(&rpu_unit(0, 3079), None).unwrap();
    }
    for unit in 2..=50u64 {
        assert!(given.step(Some(unit)).is_ok(), "{unit}");
    }
    assert!(
        given.step(Some(1)).is_ok(),
        "the first picture, after 49 later ones"
    );
}

/// A stream that starts at a CRA picture has its RASL pictures skipped, here 100 of them, more
/// than the 64 RPUs that may wait: the decoder says they won't be put out, and their RPUs go.
#[test]
fn rpus_of_skipped_pictures_go_when_the_decoder_says_so() {
    let mut rpu = Rpu::new();
    let mut given = rpu.reshaping();
    for unit in 1..=200u64 {
        rpu.see(&slice(true), None).unwrap();
        rpu.see(&rpu_unit(0, 3079), None).unwrap();
        if unit % 2 == 0 {
            assert!(given.step(Some(unit)).is_ok(), "{unit}");
        } else {
            given.unshown(Some(unit));
        }
    }
    assert!(rpu.waiting.borrow().is_empty());
}
