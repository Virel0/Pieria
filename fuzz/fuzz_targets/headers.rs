//! Reads any bytes as H.264, HEVC and AV1 configuration records, Dolby Vision's record and
//! descriptor, `dac3`, `dec3` and `ddts` boxes, AC-3 and E-AC-3 frames and programs, and DTS
//! frames with their DTS-HD substreams, DTS-UHD's box, descriptor and frames, Opus and Vorbis
//! headers and FLAC metadata, AAC's AudioSpecificConfig and ADTS header, MP4's esds box and TrueHD access
//! units; builds MP4's dac3, dec3, dOps, dfLa and esds boxes from them, each of which must read
//! back as what it was built from; splits them into NAL units, by start codes and by length
//! prefixes, read as H.264 and HEVC sequence parameter sets, and into OBUs whose sequence headers
//! are read; reads them as MPEG-4 Part 2's headers and pictures; writes an HEVC configuration
//! record from the units, which must read back as what it was written from; and reads them as an SEI payload and an AV1 metadata OBU for HDR light.
//! Nothing panics, a record that reads has 1 to 4 byte length prefixes, a header that
//! reads describes a picture with some size, and an audio frame that reads has some size.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_fmp4::setup;
use pieria_headers::{
    aac, ac3, av1, config, dolby_vision, dts, dts_hd, dts_uhd, eac3, esds, flac, h264, hdr, hevc,
    lpcm_bluray, mpeg2, mpeg4, nal, opus, truehd, vorbis, vp9,
};

fuzz_target!(|data: &[u8]| {
    let _ = hdr::sei_light(data);
    let _ = hdr::av1_light(5, data);
    for kind in [*b"mdcv", *b"clli", *b"SmDm", *b"CoLL"] {
        let _ = hdr::mp4_light(kind, data);
    }
    let layer = mpeg4::find_layer(data);
    for (at, _) in mpeg4::pictures(data) {
        let _ = layer.is_some_and(|l| l.coded(&data[at..]));
    }
    if let Ok(c) = vp9::parse_vp_config(data) {
        assert!(c.profile <= 3 && matches!(c.bit_depth, 8 | 10 | 12));
    }
    if let Ok(c) = config::parse_avc_config(data) {
        assert!((1..=4).contains(&c.nal_length_size));
    }
    if let Ok(c) = config::parse_hevc_config(data) {
        assert!((1..=4).contains(&c.nal_length_size));
    }
    if let Ok(c) = av1::parse_av1_config(data) {
        let _ = av1::find_sequence_header(&c.config_obus);
    }
    let _ = dolby_vision::parse_config(data);
    let _ = dolby_vision::parse_ts_descriptor(data);
    let _ = ac3::parse_dac3(data);
    let _ = eac3::parse_dec3(data);
    if let Ok(frame) = ac3::parse_syncframe(data) {
        assert!(frame.size() >= 2);
    }
    if let Ok(p) = eac3::program(data) {
        assert!(ac3::channel_count(p.locations) > 0);
    }
    if let Ok(v) = vorbis::parse_identification(data) {
        assert!(v.channels > 0 && v.sample_rate > 0 && v.blocksize_0 <= v.blocksize_1);
    }
    for c in [opus::parse_opus_head(data), opus::parse_dops(data)]
        .into_iter()
        .flatten()
    {
        assert!(c.channels > 0);
        if let Some(m) = c.mapping {
            assert_eq!(m.map.len(), usize::from(c.channels));
        }
    }
    for s in [flac::parse_header(data), flac::parse_dfla(data)]
        .into_iter()
        .flatten()
    {
        assert!((1..=8).contains(&s.channels) && s.min_block_size >= 16);
    }
    for block in flac::blocks(data) {
        let _ = block.map(|b| flac::parse_stream_info(b.data));
    }
    if let Ok(e) = esds::parse_esds(data)
        && let Some(info) = e.decoder_specific_info
    {
        let _ = aac::parse_audio_specific_config(&info);
    }
    if let Ok(c) = aac::parse_audio_specific_config(data) {
        assert!(aac::SAMPLE_RATES.contains(&c.sample_rate));
    }
    if let Ok(h) = aac::parse_adts(data) {
        assert!(h.frame_length >= h.header_size);
    }
    if let Ok(Some(s)) = mpeg2::find_sequence(data) {
        assert!(s.width > 0 && s.height > 0);
        let _ = (s.sample_aspect_ratio(), s.interlaced());
        if let Some(pl) = s.profile_and_level {
            let _ = mpeg2::profile_name(pl);
        }
    }
    let _ = (
        h264::starts_keyframe(data),
        hevc::starts_keyframe(data),
        mpeg2::starts_keyframe(data),
    );
    let _ = aac::sbr_at_end(data);
    let _ = aac::sbr_in_frames(2, data.chunks(64));
    if let Ok(h) = lpcm_bluray::parse_header(data) {
        assert!((1..=8).contains(&h.channels));
        assert_eq!(usize::from(h.size) % h.frame_bytes(), 0);
    }
    let _ = truehd::find_major_sync(data);
    for unit in truehd::access_units(data).take(10_000) {
        let Ok(unit) = unit else { break };
        assert!(unit.len() >= 4);
    }
    let _ = dts_uhd::parse_udts(data);
    let _ = dts_uhd::parse_ts_descriptor(data);
    if let Ok(f) = dts_uhd::parse_frame(data) {
        assert!(f.toc_size >= 1);
        if let Some(s) = f.stream {
            assert!(s.sample_rate >= s.clock_rate && s.frame_duration > 0);
            let _ = s.samples();
        }
    }
    let _ = dts::parse_ddts(data);
    let _ = dts_hd::parse_substream(data);
    if let Ok(frame) = dts::describe(data) {
        assert!(frame.size() > 0);
        let _ = frame.kind();
    }
    if let Ok(obus) = av1::obus(data) {
        for obu in obus {
            if let Ok(s) = av1::parse_sequence_header(obu.payload) {
                assert!(s.width > 0 && s.height > 0);
                assert!([8, 10, 12].contains(&s.bit_depth));
            }
        }
    }
    built_boxes(data);
    // Emulation prevention bytes taken out by the search and a byte at a time, as clause
    // 7.3.1 words it.
    let mut by_bytes = Vec::with_capacity(data.len());
    let mut zeros = 0;
    for &byte in data {
        if zeros >= 2 && byte == 0x03 {
            zeros = 0;
            continue;
        }
        zeros = if byte == 0 { zeros + 1 } else { 0 };
        by_bytes.push(byte);
    }
    assert_eq!(nal::rbsp(data), by_bytes);
    for size in 1..=4 {
        if let Ok(units) = nal::length_prefixed(data, size) {
            let held: usize = units.iter().map(|u| u.len() + usize::from(size)).sum();
            assert!(units.iter().all(|u| !u.is_empty()) && held == data.len());
        }
    }
    for unit in nal::annex_b(data).into_iter().chain([data]) {
        if let Ok(sps) = h264::parse_sps(unit) {
            assert!(sps.width > 0 && sps.height > 0);
        }
        if let Ok(sps) = hevc::parse_sps(unit) {
            assert!(sps.width > 0 && sps.height > 0);
        }
    }
    hevc_record(data);
});

/// Writes an HEVC configuration record from the first video, sequence and picture parameter
/// sets among `data`'s NAL units, as `pieria-remux` does for AVI's HEVC: one written must read
/// back with the same sets, 4-byte lengths, and the sequence parameter set's fields.
fn hevc_record(data: &[u8]) {
    let units = nal::annex_b(data);
    let first = |kind: u8| units.iter().find(|u| u.first().is_some_and(|h| (h >> 1) & 0x3F == kind));
    let (Some(vps), Some(sps), Some(pps)) = (first(32), first(33), first(34)) else {
        return;
    };
    let limits = pieria_core::Limits::default();
    let Ok(record) = config::write_hevc_config(vps, sps, pps, &limits) else {
        return;
    };
    let c = config::parse_hevc_config(&record).unwrap();
    assert_eq!(c.nal_length_size, 4);
    assert_eq!(c.units(32).collect::<Vec<_>>(), [*vps]);
    assert_eq!(c.units(33).collect::<Vec<_>>(), [*sps]);
    assert_eq!(c.units(34).collect::<Vec<_>>(), [*pps]);
    let s = hevc::parse_sequence(sps, &limits).unwrap();
    assert_eq!(c.profile_tier_level, s.profile_tier_level.general_bytes());
    assert_eq!(c.chroma_format_idc, s.chroma_format_idc);
    assert_eq!(c.bit_depth_luma, s.bit_depth_luma_minus8 + 8);
    assert_eq!(c.temporal_layers, s.sps_max_sub_layers_minus1 + 1);
}

/// The boxes `pieria-fmp4` builds from `data`, read back with the readers above.
fn built_boxes(data: &[u8]) {
    if let Ok(b) = setup::dac3(data) {
        let (c, Ok(ac3::SyncFrame::Ac3(f))) =
            (ac3::parse_dac3(&b).unwrap(), ac3::parse_syncframe(data))
        else {
            panic!("a dac3 built from something other than an AC-3 frame");
        };
        assert_eq!(
            (c.sample_rate, c.bit_rate, c.acmod, c.lfe),
            (f.sample_rate, f.bit_rate, f.acmod, f.lfe)
        );
    }
    if let Ok(b) = setup::dec3(data) {
        let c = eac3::parse_dec3(&b).unwrap();
        assert!((1..=8).contains(&c.substreams.len()));
    }
    if let Ok(b) = setup::dops(data) {
        assert_eq!(
            opus::parse_dops(&b).unwrap(),
            opus::parse_opus_head(data).unwrap()
        );
    }
    if let Ok(b) = setup::dfla(data) {
        assert_eq!(
            flac::parse_dfla(&b).unwrap(),
            flac::parse_header(data).unwrap()
        );
    }
    let built = setup::esds(1, setup::object_type::AAC, 2, 3, Some(data)).unwrap();
    let e = esds::parse_esds(&built).unwrap();
    assert_eq!(e.decoder_specific_info.as_deref(), Some(data));
}
