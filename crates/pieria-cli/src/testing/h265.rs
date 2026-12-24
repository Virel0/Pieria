//! H.265 streams for the processor path's tests that the decoder refuses part way, made from the
//! CLI's own test stream.

use pieria_headers::nal::annex_b;

use super::{crates, video_matroska};
use crate::gpu_decode::container::tests::frames;

/// The sequence parameter set `sps` of one temporal sub-layer, saying 4:2:2 instead of 4:2:0,
/// its other fields as they were.
fn four_two_two(sps: &[u8]) -> Vec<u8> {
    // Before `sps_seq_parameter_set_id` (0, coded 1) and `chroma_format_idc` (1, coded 010, and
    // 2, coded 011) come 15 bytes of header, sub-layer count, profile and level, among them the
    // bytes that keep start codes out.
    let mut zeros = 0;
    let mut payload = 0;
    let mut out = sps.to_vec();
    for byte in &mut out {
        if zeros == 2 && *byte == 3 {
            zeros = 0;
            continue;
        }
        if payload == 15 {
            assert_eq!(*byte >> 4, 0b1010, "4:2:0, in sequence parameter set 0");
            *byte |= 0b0001_0000;
            return out;
        }
        zeros = if *byte == 0 { zeros + 1 } else { 0 };
        payload += 1;
    }
    panic!("a sequence parameter set cut short");
}

/// `hevc-open-gop-176x144` as an Annex B stream, its third CRA picture's (the 17th picture
/// decoded) sequence parameter set saying 4:2:2, which the decoder refuses.
pub(crate) fn refused_part_way() -> Vec<u8> {
    let path = crates().join("pieria-cli/tests/files/hevc-open-gop-176x144.h265");
    let stream = std::fs::read(path).unwrap();
    let (mut out, mut sequences) = (Vec::new(), 0);
    for unit in annex_b(&stream) {
        out.extend_from_slice(&[0, 0, 0, 1]);
        sequences += usize::from(unit[0] >> 1 == 33);
        if unit[0] >> 1 == 33 && sequences == 3 {
            out.extend(four_two_two(unit));
        } else {
            out.extend_from_slice(unit);
        }
    }
    assert_eq!(sequences, 3);
    out
}

/// `hevc-open-gop-176x144` twice over in Matroska, the second time a second after the first: the
/// changed sequence parameter set comes in band, in the sixth and last keyframe (the 41st
/// picture decoded).
pub(crate) fn refused_part_way_matroska() -> Vec<u8> {
    let files = crates().join("pieria-cli/tests/files");
    let stream = std::fs::read(files.join("hevc-open-gop-176x144.h265")).unwrap();
    let units = annex_b(&stream);
    let sps = four_two_two(units.iter().find(|u| u[0] >> 1 == 33).unwrap());
    let (private, stored) = frames(&files.join("hevc-open-gop-176x144.mkv").into_os_string());
    let mut keys = 0;
    let mut twice = Vec::new();
    for later in [0, 1000] {
        for (at, data, key) in &stored {
            keys += usize::from(*key);
            let mut unit = Vec::new();
            if *key && keys == 6 {
                unit.extend((sps.len() as u32).to_be_bytes());
                unit.extend_from_slice(&sps);
            }
            unit.extend_from_slice(data);
            twice.push((at + later, *key, unit));
        }
    }
    assert_eq!(keys, 6);
    video_matroska(("V_MPEGH/ISO/HEVC", &private), [176, 144], twice)
}
