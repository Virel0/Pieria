//! AV1 streams for the processor path's tests that the decoder refuses part way, made from the
//! GPU decoders' own test stream.

use pieria_core::Limits;
use pieria_headers::av1::{kind, obus, temporal_units};

use super::{crates, video_matroska};
use crate::gpu_decode::container::tests::frames;

/// The temporal unit `unit`, its sequence header saying the High profile, its other bits as they
/// were.
pub(crate) fn high_profile(unit: &[u8]) -> Vec<u8> {
    let mut out = unit.to_vec();
    let sequences = obus(unit).unwrap();
    let sequence = sequences
        .iter()
        .find(|o| o.obu_type == kind::SEQUENCE_HEADER)
        .expect("a sequence header");
    // `seq_profile`, the payload's first three bits.
    let first = &mut out[sequence.payload_offset];
    assert_eq!(*first >> 5, 0, "the Main profile");
    *first |= 1 << 5;
    out
}

/// `av1-access-256x144` as OBUs, its second key frame's sequence header (the 9th frame shown)
/// saying the High profile, which the decoder refuses.
pub(crate) fn refused_part_way() -> Vec<u8> {
    let path = crates().join("pieria-gpu/tests/files/av1-access-256x144.obu");
    let stream = std::fs::read(path).unwrap();
    let units = temporal_units(&stream, &Limits::default()).unwrap();
    assert_eq!(units.len(), 16);
    let mut out = units[..8].concat();
    out.extend(high_profile(units[8]));
    out.extend(units[9..].concat());
    out
}

/// `av1-access-256x144` in Matroska, changed as [`refused_part_way`] changes it.
pub(crate) fn refused_part_way_matroska() -> Vec<u8> {
    let files = crates().join("pieria-cli/tests/files");
    let (private, stored) = frames(&files.join("av1-access-256x144.webm").into_os_string());
    let mut keys = 0;
    let changed = stored
        .into_iter()
        .map(|(at, data, key)| {
            keys += usize::from(key);
            let second = key && keys == 2;
            (at, key, if second { high_profile(&data) } else { data })
        })
        .collect();
    assert_eq!(keys, 2);
    video_matroska(("V_AV1", &private), [256, 144], changed)
}
