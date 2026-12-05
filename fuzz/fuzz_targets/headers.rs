//! Reads any bytes as H.264, HEVC and AV1 configuration records, Dolby Vision's record and
//! descriptor, `dac3`, `dec3` and `ddts` boxes, AC-3 and E-AC-3 frames and programs, and DTS
//! frames with their DTS-HD substreams, DTS-UHD's box, descriptor and frames, Opus headers and
//! FLAC metadata, AAC's AudioSpecificConfig and ADTS header, MP4's esds box and TrueHD access
//! units; splits them into
//! NAL units, by start codes and by length prefixes, read as H.264 and HEVC sequence parameter sets, and into OBUs whose sequence headers
//! are read. Nothing panics, a record that reads has 1 to 4 byte length prefixes, a header that
//! reads describes a picture with some size, and an audio frame that reads has some size.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_headers::{
    aac, ac3, av1, config, dolby_vision, dts, dts_hd, dts_uhd, eac3, esds, flac, h264, hevc,
    lpcm_bluray, mpeg2, nal, opus, truehd,
};

fuzz_target!(|data: &[u8]| {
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
    let _ = nal::rbsp(data);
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
});
