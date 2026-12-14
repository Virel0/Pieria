//! H.264 streams for the processor path's tests: one the decoder refuses part way, made from
//! `pieria-h264`'s own test stream, and an Annex B stream put in Matroska.

use std::io::Cursor;

use pieria_core::Limits;
use pieria_headers::nal::annex_b;
use pieria_mkv::{Contents, Frame, Lace, TrackKind, Writer};

use super::{crates, track};

/// `pieria-h264`'s `crop-122x92` three times over, the third copy's sequence parameter set
/// saying High 10 (`profile_idc` 110, its other fields as they were): 12 frames decode, then
/// the third copy's IDR picture is refused, as the decoder doesn't decode that profile.
pub(crate) fn refused_part_way() -> Vec<u8> {
    let path = crates().join("pieria-h264/tests/files/crop-122x92.h264");
    let frames = std::fs::read(path).unwrap();
    let mut out = Vec::new();
    for copy in 0..3 {
        for unit in annex_b(&frames) {
            out.extend_from_slice(&[0, 0, 0, 1]);
            let mut unit = unit.to_vec();
            if copy == 2 && unit[0] & 0x1F == 7 {
                assert_eq!(unit[1], 100, "a High profile sequence");
                unit[1] = 110;
            }
            out.extend(unit);
        }
    }
    out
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
