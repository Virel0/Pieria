//! What is refused as unsupported.

use pieria_core::{Error, Limits};
use pieria_headers::hevc::{
    Pps, PpsRangeExtension, Sps, SpsRangeExtension, parse_picture, parse_sequence,
};

use super::*;
use crate::craft::{Config, parameter_sets};
use crate::error::DecodeError;

fn sets(config: &Config) -> (Sps, Pps) {
    let sets = parameter_sets(config);
    let sps = parse_sequence(&sets[1], &Limits::default()).unwrap();
    let pps = parse_picture(&sets[2], &sps).unwrap();
    (sps, pps)
}

fn refused(sps: &Sps, pps: &Pps) -> &'static str {
    match supported(sps, pps) {
        Err(DecodeError::Stream(Error::Unsupported { what, .. })) => what,
        other => panic!("{other:?}"),
    }
}

#[test]
fn main_and_main_10_are_taken() {
    let (sps, pps) = sets(&Config::default());
    assert!(supported(&sps, &pps).is_ok());
    let ten = Config {
        bit_depth: 10,
        uniform: Some([2, 2]),
        ..Config::default()
    };
    let (sps, pps) = sets(&ten);
    assert!(supported(&sps, &pps).is_ok());
    // Range extensions present with nothing switched on change nothing.
    let mut plain = sps.clone();
    plain.range_extension = Some(SpsRangeExtension::default());
    assert!(supported(&plain, &pps).is_ok());
}

#[test]
fn other_formats_and_tools_are_refused() {
    let (sps, pps) = sets(&Config::default());
    for format in [0, 2, 3] {
        let mut s = sps.clone();
        s.chroma_format_idc = format;
        assert_eq!(refused(&s, &pps), "HEVC chroma formats other than 4:2:0");
    }
    for depths in [(1, 1), (4, 4), (0, 2), (2, 0)] {
        let mut s = sps.clone();
        (s.bit_depth_luma_minus8, s.bit_depth_chroma_minus8) = depths;
        assert_eq!(refused(&s, &pps), "HEVC bit depths other than 8 and 10");
    }
    let mut s = sps.clone();
    s.range_extension = Some(SpsRangeExtension {
        implicit_rdpcm_enabled: true,
        ..SpsRangeExtension::default()
    });
    assert_eq!(refused(&s, &pps), "HEVC range extension tools");
    let mut p = pps.clone();
    p.range_extension = Some(PpsRangeExtension {
        log2_max_transform_skip_block_size_minus2: 1,
        cross_component_prediction_enabled: false,
        chroma_qp_offset_list: None,
        log2_sao_offset_scale_luma: 0,
        log2_sao_offset_scale_chroma: 0,
    });
    assert_eq!(refused(&sps, &p), "HEVC range extension tools");
}

#[test]
fn tiles_with_wavefronts_are_refused() {
    let both = Config {
        uniform: Some([2, 2]),
        wavefront: true,
        ..Config::default()
    };
    let (sps, pps) = sets(&both);
    assert_eq!(refused(&sps, &pps), "HEVC tiles together with wavefronts");
}

#[test]
fn profiles_with_tools_the_headers_pass_over_are_refused() {
    let (mut sps, pps) = sets(&Config::default());
    // Screen content coding (9).
    let general = &mut sps.profile_tier_level.general;
    (general.profile_idc, general.compatibility_flags) = (9, 1 << (31 - 9));
    assert_eq!(
        refused(&sps, &pps),
        "HEVC profiles other than the Main and range extensions ones"
    );
    // Such a stream that says it conforms to Main is taken, and one of the range extensions'
    // profiles that uses none of their tools, as an intra-only encode.
    sps.profile_tier_level.general.compatibility_flags |= 1 << (31 - 1);
    assert!(supported(&sps, &pps).is_ok());
    let general = &mut sps.profile_tier_level.general;
    (general.profile_idc, general.compatibility_flags) = (4, 1 << (31 - 4));
    assert!(supported(&sps, &pps).is_ok());
}
