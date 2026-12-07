//! Makes a synthetic Dolby Vision profile 7 test file from an MP4 file with one HEVC track:
//! `dolby_vision_p7 IN.mp4 OUT.mp4 fel|mel|p81` writes a fragmented MP4 whose frames each gain an
//! enhancement layer NAL unit (type 63, a few filler bytes) and a profile 7 RPU written by
//! Pieria's RPU writer, with a profile 7 record (`dvcC`). `fel` gives a residual that the
//! non-linear quantization can make non-zero (slope and threshold set), `mel` one it always
//! makes zero; `p81` writes profile 8.1 instead (RPUs without the enhancement layer, no type 63
//! units, a `dvvC` record), for checking that other profiles pass unchanged. ffmpeg then copies the result into ordinary MP4 and Matroska files
//! (`tests/files/make.sh`).

use std::ops::ControlFlow;

use pieria_core::Limits;
use pieria_fmp4::{DolbyVision, Sample, SampleEntry, TrackRun, TrackSetup, VideoCodec};
use pieria_headers::dolby_vision::rpu::{
    Coef, Dm, ExtBlock, Frame, Nlq, NlqHeader, Piece, Prediction, RawBits, Rpu, Sequence, Tail,
};
use pieria_headers::dolby_vision::{DolbyVisionConfig, write_config};
use pieria_headers::{config, nal};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [input, output, kind] = args.as_slice() else {
        return Err("usage: dolby_vision_p7 IN.mp4 OUT.mp4 fel|mel|p81".into());
    };
    let fel = kind == "fel";
    let p81 = kind == "p81";
    let source = std::fs::File::open(input)?;
    let limits = Limits::default();
    let report = pieria_probe::probe(&source, &limits)?;
    let (width, height) = report
        .streams
        .iter()
        .find_map(|s| match &s.details {
            pieria_probe::Details::Video(v) => {
                Some((u16::try_from(v.width).ok()?, u16::try_from(v.height).ok()?))
            }
            _ => None,
        })
        .ok_or("no video")?;
    let movie = pieria_mp4::read(&source, &limits)?;
    let (track, entry) = movie
        .tracks
        .iter()
        .find_map(|t| {
            t.entries
                .first()
                .filter(|e| e.atom(b"hvcC").is_some())
                .map(|e| (t, e))
        })
        .ok_or("no HEVC track")?;
    let hvcc = entry.atom(b"hvcC").ok_or("not HEVC")?.to_vec();
    let size = usize::from(config::parse_hevc_config(&hvcc)?.nal_length_size);
    let mut frames = Vec::new();
    pieria_mp4::each_sample(&source, &movie, &[track.id], None, &limits, |s| {
        frames.push(s);
        Ok(ControlFlow::Continue(()))
    })?;
    let datas = frames
        .iter()
        .enumerate()
        .map(|(i, f)| with_rpu(&f.data, i, size, fel, p81))
        .collect::<Result<Vec<_>, _>>()?;
    let samples: Vec<Sample<'_>> = frames
        .iter()
        .zip(&datas)
        .map(|(f, data)| Sample {
            data,
            duration: f.duration,
            composition_offset: i32::try_from(
                i128::from(f.sample.presentation_time) - i128::from(f.sample.decode_time),
            )
            .unwrap_or(0),
            sync: f.sample.sync,
        })
        .collect();
    let record = write_config(&DolbyVisionConfig {
        version_major: 1,
        version_minor: 0,
        profile: if p81 { 8 } else { 7 },
        level: 1,
        rpu_present: true,
        el_present: !p81,
        bl_present: true,
        bl_signal_compatibility_id: if p81 { 1 } else { 6 },
        md_compression: 0,
    });
    let setup = TrackSetup {
        id: 1,
        timescale: track.timescale,
        language: None,
        entry: SampleEntry::Video {
            width,
            height,
            codec: VideoCodec::Hevc {
                config: hvcc,
                dolby_vision: Some(DolbyVision {
                    kind: if p81 { *b"dvvC" } else { *b"dvcC" },
                    record: record.to_vec(),
                }),
            },
        },
        extra: Vec::new(),
    };
    let mut out = pieria_fmp4::init_segment(&[setup])?;
    let times: Vec<u64> = frames.iter().map(|f| f.sample.decode_time).collect();
    fragments(&mut out, &samples, &times)?;
    std::fs::write(output, out)?;
    Ok(())
}

/// Frame `i`'s data with an enhancement layer NAL unit (not for `p81`) and an RPU after it.
fn with_rpu(
    source: &[u8],
    i: usize,
    size: usize,
    fel: bool,
    p81: bool,
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    // Any RPU or enhancement layer unit the frame had already is left out.
    let mut data = Vec::with_capacity(source.len() + 512);
    for u in nal::length_prefixed(source, u8::try_from(size)?)? {
        if u.first().is_some_and(|b| (b >> 1) & 0x3F < 62) {
            let length = u.len().to_be_bytes();
            data.extend_from_slice(length.get(length.len() - size..).ok_or("length size")?);
            data.extend_from_slice(u);
        }
    }
    let el = [0x7E, 0x01, 0xA5, u8::try_from(i % 256)?, 0x5A];
    let mut rpu = rpu(fel, u64::try_from(i)?);
    if p81 {
        to_81(&mut rpu);
    }
    let rpu = rpu.write(None)?;
    let mut unit = vec![0x7C, 0x01];
    unit.extend_from_slice(&nal::emulation_prevented(&rpu));
    let units: &[&[u8]] = if p81 { &[&unit] } else { &[&el, &unit] };
    for u in units {
        let length = u.len().to_be_bytes();
        data.extend_from_slice(length.get(length.len() - size..).ok_or("length size")?);
        data.extend_from_slice(u);
    }
    Ok(data)
}

/// A fragment per group of pictures, as each run starts with its key frame.
fn fragments(
    out: &mut Vec<u8>,
    samples: &[Sample<'_>],
    times: &[u64],
) -> Result<(), pieria_core::Error> {
    let mut start = 0;
    let mut sequence = 1;
    while start < samples.len() {
        let end = (start + 1..samples.len())
            .find(|&k| samples.get(k).is_some_and(|s| s.sync))
            .unwrap_or(samples.len());
        out.extend(pieria_fmp4::fragment(
            sequence,
            &[TrackRun {
                track_id: 1,
                base_decode_time: times.get(start).copied().unwrap_or(0),
                samples: samples.get(start..end).unwrap_or(&[]),
            }],
        )?);
        start = end;
        sequence += 1;
    }
    Ok(())
}

/// Profile 8.1's form of the same RPU, built by hand: no residual, no non-linear quantization.
fn to_81(rpu: &mut Rpu) {
    if let Some(s) = &mut rpu.sequence {
        s.el_spatial_resampling_filter = false;
        s.disable_residual = true;
    }
    if let Prediction::Sent(f) = &mut rpu.prediction {
        f.nlq_header = None;
        f.nlq = None;
    }
}

fn coef(int: i64, frac: u64) -> Coef {
    Coef { int, frac }
}

/// A profile 7 RPU whose values change with the frame `i`, so a misplaced one shows.
fn rpu(fel: bool, i: u64) -> Rpu {
    let sequence = Sequence {
        chroma_resampling_explicit_filter: false,
        coefficient_data_type: 0,
        coefficient_log2_denom: 23,
        vdr_rpu_normalized_idc: 1,
        bl_video_full_range: false,
        bl_bit_depth_minus8: 2,
        el_bit_depth_minus8: 2,
        vdr_bit_depth_minus8: 4,
        spatial_resampling_filter: false,
        reserved_zero_3bits: 0,
        el_spatial_resampling_filter: true,
        disable_residual: false,
    };
    let poly = |k: u64| Piece::Polynomial {
        order_minus1: 1,
        coefs: vec![
            coef(0, 1000 + 77 * k + i),
            coef(1, 4_000_000 + 1111 * k),
            coef(-1, 8_000_000 - 999 * k),
        ],
    };
    let mmr = Piece::Mmr {
        order_minus1: 0,
        constant: coef(0, 12_345 + i),
        coefs: vec![
            [0u64, 1, 2, 3, 4, 5, 6].map(|j| coef(i64::try_from(j % 2).unwrap_or(0), 1000 * j)),
        ],
    };
    let (slope, threshold) = if fel {
        (2_000_000 + i, 3_000_000)
    } else {
        (0, 0)
    };
    let frame = Frame {
        vdr_rpu_id: 0,
        mapping_color_space: 0,
        mapping_chroma_format_idc: 0,
        pivots: [vec![0, 512, 511], vec![0, 1023], vec![0, 1023]],
        nlq_header: Some(NlqHeader {
            method: 0,
            pivots: [0, 1023],
        }),
        pieces: [vec![poly(0), poly(1)], vec![mmr], vec![poly(2)]],
        nlq: Some([0u16, 1, 2].map(|k| Nlq {
            offset: 512 + k,
            vdr_in_max: coef(1, 0),
            slope: coef(0, slope),
            threshold: coef(0, threshold),
        })),
    };
    // A level 1 block: three 12-bit PQ values, then four zero bits to fill five bytes.
    let level1 = [0x00, 0x7C, 0x0B, 0xD0, 0x00];
    let dm = Dm {
        affected_dm_metadata_id: 0,
        current_dm_metadata_id: 0,
        scene_refresh_flag: u64::from(i == 0),
        ycc_to_rgb: [8192, 0, 12900, 8192, -1534, -3836, 8192, 15201, 0],
        ycc_to_rgb_offset: [0, 1 << 29, 1 << 29],
        rgb_to_lms: [5845, 9702, 837, 2568, 12256, 1561, 0, 679, 15705],
        signal_eotf: 65535,
        signal_eotf_params: [0, 0],
        signal_eotf_param2: 0,
        signal_bit_depth: 12,
        signal_color_space: 0,
        signal_chroma_format: 0,
        signal_full_range_flag: 1,
        source_min_pq: 62,
        source_max_pq: 3696,
        source_diagonal: 42,
        ext_blocks: vec![ExtBlock {
            level: 1,
            payload: RawBits::new(level1.to_vec(), 40).unwrap_or_default(),
        }],
    };
    Rpu {
        rpu_format: 0,
        vdr_rpu_profile: 1,
        vdr_rpu_level: 0,
        sequence: Some(sequence),
        prediction: Prediction::Sent(Box::new(frame)),
        dm: Some(dm),
        tail: Tail::default(),
    }
}
