//! VC-1 in Matroska (`V_MS/VFW/FOURCC`) and ASF, as the decoder takes it. The `BITMAPINFOHEADER` in
//! the track's private data, or the ASF stream's own, names the profile (`docs/decisions/vc1-headers.md`): for `WVC1`, the
//! Advanced profile, the setup data after it holds the sequence header and entry point, each
//! after a start code, and each frame holds its BDUs after theirs (SMPTE ST 421:2013, annex E),
//! so both are split at the start codes. For `WMV3`, the Simple or Main profile, the setup data
//! is `STRUCT_C` (annex J.2), and the decoder is first handed annex L's sequence layer (table
//! 265) built from it and the structure's size, then each frame whole: a frame of one byte or
//! none is a skipped picture (clause 7.1.1.4), so even an empty one is handed on.

use pieria_core::Error;
use pieria_headers::nal;

use super::{Split, unsupported};
use crate::File;

/// The largest picture side annex J.1.3 and J.1.4 allow.
const MAX_SIZE: u32 = 8192;

/// How track `id` of `file` is split, and the units before its first frame.
pub(super) fn layout(file: &File<'_>, id: u64) -> Result<(Split, Vec<Vec<u8>>), Error> {
    let bitmap = match file {
        File::Matroska(_) => pieria_avi::bitmap_info(&crate::ts::config(file, id, b"    ")?, 0)?,
        File::Asf(asf) => match &crate::input::asf::stream(asf, id)?.format {
            pieria_asf::Format::Video(b) => b.clone(),
            pieria_asf::Format::Audio(_) => return Err(unsupported("VC-1 that isn't video")),
        },
        _ => {
            return Err(unsupported("decoding VC-1 other than from Matroska or ASF"));
        }
    };
    match &bitmap.compression.map(|b| b.to_ascii_uppercase()) {
        b"WVC1" => {
            let units = nal::annex_b(&bitmap.extra);
            Ok((
                Split::StartCodes {
                    hevc: false,
                    dropped: &[],
                },
                units.into_iter().map(<[u8]>::to_vec).collect(),
            ))
        }
        b"WMV3" => {
            let struct_c = bitmap
                .extra
                .first_chunk::<4>()
                .ok_or(unsupported("WMV3 without its STRUCT_C"))?;
            let side = |s: i32| Some(s.unsigned_abs()).filter(|s| (2..=MAX_SIZE).contains(s));
            let (Some(width), Some(height)) = (side(bitmap.width), side(bitmap.height)) else {
                return Err(unsupported("WMV3 of a size outside 2 to 8192"));
            };
            Ok((Split::Whole, vec![sequence_layer(*struct_c, width, height)]))
        }
        _ => Err(unsupported("VC-1 other than WVC1 or WMV3")),
    }
}

/// Annex L's sequence layer (table 265) for a stream of `STRUCT_C` `struct_c` and pictures of
/// `width` by `height`: the frame count unknown (0xFFFFFF), `STRUCT_A` the size, `STRUCT_B`
/// level 0 at a variable rate with no HRD values, and the frame rate unknown (0xFFFFFFFF).
fn sequence_layer(struct_c: [u8; 4], width: u32, height: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(36);
    out.extend(0xC5FF_FFFF_u32.to_le_bytes());
    out.extend(4_u32.to_le_bytes());
    out.extend(struct_c);
    for word in [height, width, 12, 0, 0, u32::MAX] {
        out.extend(word.to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use pieria_headers::vc1::{StructC, parse_sequence_layer};

    #[test]
    fn the_sequence_layer_reads_back() {
        let layer = sequence_layer([0x45, 0xF9, 0x18, 0x00], 352, 288);
        let read = parse_sequence_layer(&layer).unwrap();
        assert_eq!((read.width, read.height, read.frames), (352, 288, None));
        let StructC::SimpleMain(m) = read.struct_c else {
            panic!("not Simple or Main");
        };
        assert!(m.loop_filter && m.vstransform);
        assert_eq!((m.dquant, read.frame_rate), (1, None));
    }
}
