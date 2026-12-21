//! Whether a video stream's first frame carries HDR10+ dynamic metadata (SMPTE ST 2094-40), as
//! ffprobe shows it in that frame's side data (`docs/observations/hdr10-plus.md`): an ITU-T T.35
//! message in an H.264 or HEVC SEI NAL unit or an AV1 metadata OBU, or a Matroska block addition
//! of ITU-T T.35 metadata.

use pieria_headers::{av1, config, hdr, nal};

use crate::Codec;

/// How the NAL units of a frame are laid out.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Units {
    /// Each after its length, of this many bytes, as MP4 and Matroska store H.264 and HEVC.
    Lengths(usize),
    /// After start codes, as a transport stream carries them.
    StartCodes,
}

/// The Matroska BlockAddIDType of ITU-T T.35 metadata, and the BlockAddID WebM gives it where
/// no mapping names it.
const T35_ADDITION: u64 = 4;

/// Whether `frame`, of `codec`, carries HDR10+ metadata: in an SEI NAL unit (H.264 type 6,
/// HEVC prefix type 39) or an AV1 metadata OBU.
pub(crate) fn in_frame(codec: &Codec, frame: &[u8], units: Units) -> bool {
    let sei = |unit: &[u8]| match codec {
        Codec::H264 => unit.first().is_some_and(|b| b & 0x1F == 6) && light(unit.get(1..)),
        Codec::Hevc => unit.first().is_some_and(|b| (b >> 1) & 0x3F == 39) && light(unit.get(2..)),
        _ => false,
    };
    match (codec, units) {
        (Codec::H264 | Codec::Hevc, Units::Lengths(size)) => {
            crate::video::length_prefixed(frame, size).any(sei)
        }
        (Codec::H264 | Codec::Hevc, Units::StartCodes) => nal::annex_b(frame).into_iter().any(sei),
        (Codec::Av1, _) => av1::obus(frame).is_ok_and(|obus| {
            obus.iter()
                .any(|o| hdr::av1_light(o.obu_type, o.payload).hdr10_plus)
        }),
        _ => false,
    }
}

/// How an H.264 or HEVC configuration record (`avcC`, `hvcC`, or Matroska's codec private data)
/// says its frames' NAL units are laid out: each after a length of its size, 4 bytes where the
/// record can't be read.
pub(crate) fn units(codec: &Codec, record: &[u8]) -> Units {
    let size = match codec {
        Codec::H264 => config::parse_avc_config(record)
            .ok()
            .map(|c| c.nal_length_size),
        Codec::Hevc => config::parse_hevc_config(record)
            .ok()
            .map(|c| c.nal_length_size),
        _ => None,
    };
    Units::Lengths(usize::from(size.unwrap_or(4)))
}

fn light(payload: Option<&[u8]>) -> bool {
    payload.is_some_and(|p| hdr::sei_light(p).hdr10_plus)
}

/// Whether a Matroska block's additions carry HDR10+ metadata: one whose BlockAddID the track
/// maps to ITU-T T.35 metadata, or is 4 with no mapping, as WebM gives it, holding an HDR10+
/// T.35 message.
pub(crate) fn in_additions(track: &pieria_mkv::Track, additions: &[pieria_mkv::BlockMore]) -> bool {
    additions.iter().any(|a| {
        let mapped = track.block_additions.iter().find(|m| m.value == Some(a.id));
        let t35 = mapped.map_or(a.id == T35_ADDITION, |m| m.id_type == T35_ADDITION);
        t35 && hdr::is_hdr10_plus(&a.data)
    })
}
