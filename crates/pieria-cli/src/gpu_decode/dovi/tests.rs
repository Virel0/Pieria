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
pub(crate) fn rpu_unit(offset: u64, max_pq: u16) -> Vec<u8> {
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

#[test]
fn rpus_of_pictures_a_decoder_is_silent_about_make_room_for_later_ones() {
    let mut rpu = Rpu::new();
    rpu.untold();
    let mut given = rpu.reshaping();
    for offset in 0..80 {
        rpu.see(&slice(true), None).unwrap();
        rpu.see(&rpu_unit(offset % 8, 3079), None).unwrap();
    }
    // The first 16 have gone, and the others wait as they do elsewhere.
    assert!(given.step(Some(16)).is_err());
    assert_eq!(given.step(Some(17)).unwrap().composer.luma(0), 0);
    assert_eq!(given.step(Some(80)).unwrap().composer.luma(0), 7 * 256);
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
    assert!(rpu.waiting.borrow().rpus.is_empty());
}

/// The decoder knows a skipped picture won't come out at its first slice, before the access
/// unit's RPU, its last unit, is read: the RPU is let go as it comes, so 100 skipped pictures, more
/// than the 64 that may wait, don't stop the decode.
#[test]
fn rpus_released_before_they_come_are_dropped_as_they_come() {
    let mut rpu = Rpu::new();
    let mut given = rpu.reshaping();
    for unit in 1..=100u64 {
        assert_eq!(rpu.see(&slice(true), None).unwrap(), (Some(unit), true));
        given.unshown(Some(unit));
        rpu.see(&rpu_unit(0, 3079), None).unwrap();
    }
    let waiting = rpu.waiting.borrow();
    assert!(waiting.rpus.is_empty() && waiting.released.is_empty());
}

/// The late-CRA stream (a stream cut mid-GOP: 79 pictures before its first IRAP picture, with
/// no parameter sets yet, then its CRA picture's RASL pictures, all skipped, 16 pictures put out)
/// as Dolby Vision profile 5, an RPU as the last unit of each access unit.
fn cut_mid_gop() -> Vec<u8> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-gpu/tests/files/hevc-late-cra-176x144.h265");
    let data = std::fs::read(path).unwrap();
    let (mut out, mut open) = (Vec::new(), false);
    let mut put = |unit: &[u8]| out.extend([&[0, 0, 0, 1], unit].concat());
    for unit in nal::annex_b(&data) {
        let kind = (unit[0] >> 1) & 0x3F;
        if open && ((32..=35).contains(&kind) || (kind < 32 && unit[2] & 0x80 != 0)) {
            put(&rpu_unit(0, 3079));
            open = false;
        }
        put(unit);
        open |= kind < 32;
    }
    put(&rpu_unit(0, 3079));
    out
}

/// Through the H.265 front end, units in the order `Decoder::run` takes them, a stream cut
/// mid-GOP: every RPU of a picture put out is there when it is asked for, and none of the
/// skipped pictures' RPUs is left waiting.
#[test]
fn a_stream_cut_mid_gop_leaves_no_rpus_behind() {
    use pieria_gpu::decode::Step;
    use pieria_gpu::decode::hevc::Stream;
    let data = cut_mid_gop();
    let mut stream = Stream::new(&pieria_core::Limits::default());
    stream.report_unshown(true);
    let mut rpu = Rpu::new();
    let mut given = rpu.reshaping();
    let (mut shown, mut steps) = (0, Vec::new());
    let mut hand_over = |stream: &mut Stream, steps: &mut Vec<_>| {
        for step in steps.drain(..) {
            if let Step::Output { tag, .. } = step {
                given.step(tag).unwrap();
                shown += 1;
            }
        }
        stream
            .take_unshown()
            .into_iter()
            .for_each(|t| given.unshown(t));
    };
    for unit in nal::annex_b(&data) {
        let (tag, seen) = rpu.see(unit, None).unwrap();
        stream.set_tag(tag);
        if seen {
            stream.push(unit, &mut steps).unwrap();
        }
        hand_over(&mut stream, &mut steps);
    }
    stream.finish(&mut steps);
    hand_over(&mut stream, &mut steps);
    assert!(stream.stats().skipped_pictures + stream.stats().skipped_slices > 64);
    assert_eq!(shown, 16);
    let waiting = rpu.waiting.borrow();
    assert!(waiting.rpus.is_empty() && waiting.released.is_empty());
}

/// Run on a machine whose GPU decodes H.265 through Vulkan Video and runs compute shaders:
/// `gpu-decode --dolby-vision 5` decodes the stream cut mid-GOP, its skipped pictures' RPUs let
/// go, and writes its 16 pictures.
#[test]
#[ignore = "needs a GPU whose Vulkan driver decodes H.265 and runs compute shaders"]
fn decodes_profile_5_cut_mid_gop() {
    let dir = std::env::temp_dir().join(format!("pieria-dovi-cut-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (input, output) = (dir.join("cut.h265"), dir.join("cut.yuv"));
    std::fs::write(&input, cut_mid_gop()).unwrap();
    let mut args = vec![input.into_os_string(), "-o".into(), output.into_os_string()];
    args.extend(self::args("--dolby-vision 5"));
    let decoded = crate::gpu_decode::decode(&options(&args).unwrap());
    let _ = std::fs::remove_dir_all(&dir);
    let summary = decoded.unwrap_or_else(|f| panic!("{} {}", f.code, f.message));
    assert_eq!(summary.frames, 16);
}

#[test]
fn each_sequences_light_is_its_first_rpus() {
    let mut rpu = Rpu::new();
    let mut light = |units: &[&[u8]]| {
        for unit in units {
            rpu.see(unit, None).unwrap();
        }
        let light = rpu.lit(Stream::default()).light;
        (light.mastering_peak, rpu.begins)
    };
    let (sps, slice) = ([33 << 1, 1, 0], [1 << 1, 1, 0x80]);
    let (dim, bright) = (rpu_unit(0, 2081), rpu_unit(0, 3079));
    assert_eq!(light(&[&sps]), (None, false));
    assert_eq!(light(&[&slice]), (None, true));
    let first = light(&[&dim]);
    assert!(first.0.is_some() && !first.1);
    // A later RPU of the same sequence changes nothing; the next sequence's first does.
    assert_eq!(light(&[&slice, &bright]), first);
    assert_eq!(light(&[&sps, &slice]).0, first.0);
    assert!(light(&[&bright]).0 > first.0);
    // What the stream says itself comes first.
    let mut stream = Stream::default();
    stream.light.mastering_peak = Some(1000.0);
    assert_eq!(rpu.lit(stream), stream);
}
