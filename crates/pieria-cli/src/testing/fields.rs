//! H.264 streams with a field picture, which no encoder at hand writes, made from x264's
//! streams coded as possibly interlaced in frames: a slice header rewritten as a field's, alone
//! or part way through, as an Annex B stream or in Matroska.

use std::io::Cursor;

use pieria_core::Limits;
use pieria_headers::nal::{annex_b, emulation_prevented, rbsp};
use pieria_mkv::{Contents, Frame, Lace, TrackKind, Writer};

use super::{crates, track};

/// The bits of `bytes`, most significant first.
fn bits(bytes: &[u8]) -> Vec<bool> {
    bytes
        .iter()
        .flat_map(|b| (0..8).rev().map(move |k| b >> k & 1 == 1))
        .collect()
}

/// `stream`, whose sequence may code fields (`frame_mbs_only_flag` clear) and whose pictures
/// are frames, with the first slice of its IDR picture numbered `idr` (from 0) made a top field
/// picture: `field_pic_flag` 1 and `bottom_field_flag` 0 put in after its `frame_num`.
pub(crate) fn idr_as_field(stream: &[u8], idr: usize) -> Vec<u8> {
    let units = annex_b(stream);
    let sps = units.iter().find(|u| u[0] & 0x1F == 7).unwrap();
    let sps = pieria_headers::h264::parse_sequence(sps, &Limits::default()).unwrap();
    assert!(!sps.frame_mbs_only && !sps.mb_adaptive_frame_field);
    let (mut out, mut seen) = (Vec::new(), 0);
    for unit in units {
        out.extend_from_slice(&[0, 0, 0, 1]);
        // An IDR slice that starts its picture: first_mb_in_slice 0, a single 1 bit.
        let first_of_idr = unit[0] & 0x1F == 5 && unit[1] & 0x80 != 0;
        if first_of_idr {
            seen += 1;
        }
        if !first_of_idr || seen != idr + 1 {
            out.extend_from_slice(unit);
            continue;
        }
        let mut b = bits(&rbsp(&unit[1..]));
        // first_mb_in_slice, slice_type and pic_parameter_set_id, then frame_num.
        let mut at = 0;
        for _ in 0..3 {
            let zeros = b[at..].iter().take_while(|&&x| !x).count();
            at += 2 * zeros + 1;
        }
        at += usize::from(sps.log2_max_frame_num_minus4) + 4;
        b.splice(at..at, [true, false]);
        b.resize(b.len().div_ceil(8) * 8, false);
        let rbsp: Vec<u8> = b
            .chunks(8)
            .map(|c| c.iter().fold(0, |v, &x| v << 1 | u8::from(x)))
            .collect();
        out.push(unit[0]);
        out.extend(emulation_prevented(&rbsp));
    }
    out
}

/// `pieria-h264`'s `crop-122x92` three times over, the third copy's IDR picture made a field:
/// 12 frames decode, then a field picture comes part way.
pub(crate) fn field_part_way() -> Vec<u8> {
    let path = crates().join("pieria-h264/tests/files/crop-122x92.h264");
    let frames = std::fs::read(path).unwrap();
    idr_as_field(&frames.repeat(3), 2)
}

/// The Annex B stream `stream` of `size` pictures in Matroska, a frame 40 ms after the last in
/// decoding order, each led by an access unit delimiter and marked a keyframe where it holds
/// an IDR slice; its first sequence and picture parameter sets as its configuration.
pub(crate) fn h264_matroska(stream: &[u8], size: [u64; 2]) -> Vec<u8> {
    let units = annex_b(stream);
    let first = |kind: u8| *units.iter().find(|u| u[0] & 0x1F == kind).unwrap();
    let (sps, pps) = (first(7), first(8));
    let mut private = vec![1, sps[1], sps[2], sps[3], 0xFF, 0xE1];
    private.extend((sps.len() as u16).to_be_bytes());
    private.extend(sps);
    private.push(1);
    private.extend((pps.len() as u16).to_be_bytes());
    private.extend(pps);
    // Frames, each from the first slice of a picture (first_mb_in_slice 0) on.
    let mut frames: Vec<(bool, Vec<u8>)> = Vec::new();
    let mut pending: Vec<u8> = Vec::new();
    for unit in units {
        let kind = unit[0] & 0x1F;
        if matches!(kind, 1 | 5) && unit[1] & 0x80 != 0 {
            let mut data = vec![0, 0, 0, 2, 0x09, 0xF0];
            data.append(&mut pending);
            frames.push((false, data));
        }
        let target = match frames.last_mut() {
            Some((key, data)) if matches!(kind, 1 | 5) => {
                *key |= kind == 5;
                data
            }
            _ => &mut pending,
        };
        target.extend((unit.len() as u32).to_be_bytes());
        target.extend_from_slice(unit);
    }
    let mut video = track(1, TrackKind::Video, "V_MPEG4/ISO/AVC", &private);
    if let Some(v) = video.video.as_mut() {
        (v.pixel_width, v.pixel_height) = (size[0], size[1]);
    }
    let contents = Contents {
        timestamp_scale: 1_000_000,
        title: None,
        date_utc_ns: None,
        duration_ns: None,
        segment_uuid: None,
        prev_uuid: None,
        next_uuid: None,
        tracks: &[video],
        chapters: &[],
        tags: &[],
    };
    let mut writer = Writer::new(Cursor::new(Vec::new()), &contents, &Limits::default()).unwrap();
    for (n, (keyframe, data)) in frames.into_iter().enumerate() {
        let frame = Frame {
            track: 1,
            timestamp: n as i64 * 40,
            keyframe,
            duration: None,
            lace: Lace { index: 0, count: 1 },
            discard_padding: None,
            additions: Vec::new(),
            data,
        };
        writer.frame(frame).unwrap();
    }
    writer.finish().unwrap().into_inner()
}
