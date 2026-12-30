//! Reading the headers codecs put at the start of a stream, written from free specifications.
//!
//! - [`nal`]: NAL units split out of an Annex B byte stream, with emulation prevention removed
//!   (ITU-T H.264 and H.265).
//! - [`h264`]: H.264 parameter sets, slice headers and picture order counts (ITU-T H.264,
//!   clauses 7.3, 7.4 and 8.2.1, and annex E).
//! - [`hevc`]: HEVC NAL unit headers and video, sequence and picture parameter sets (ITU-T
//!   H.265, clauses 7.3 and 7.4, and annex E).
//! - [`aac`] and [`esds`]: AAC's AudioSpecificConfig and ADTS header, and MP4's `esds` box,
//!   learned by observation (`docs/observations/`), as the standards defining them are paid.
//! - [`latm`]: AAC in LATM and its LOAS sync layer, as DVB broadcasts carry it, learned by
//!   observation of ffmpeg's decoder (`docs/observations/aac-latm.md`), as the standard
//!   defining it is paid.
//! - [`config`]: H.264's and HEVC's configuration records in MP4 and Matroska (`avcC`, `hvcC`),
//!   whose layout was learned by observation (`docs/observations/`), as the standard defining
//!   them is paid.
//! - [`ac3`] and [`eac3`]: AC-3 and E-AC-3 sync frame headers and MP4's `dac3` and `dec3` boxes
//!   (ETSI TS 102 366), with Dolby Atmos's joint object coding signalled in both (ETSI TS 103 420).
//! - [`dts`] and [`dts_hd`]: DTS core frame headers, MP4's `ddts` box and DTS-HD's extension
//!   substream with its audio assets (ETSI TS 102 114).
//! - [`dts_uhd`]: DTS-UHD, DTS:X's streaming format: MP4's `udts` box, the transport stream
//!   descriptor and frames' stream parameters (ETSI TS 103 491).
//! - [`truehd`]: Dolby TrueHD's access units and whether a stream carries Dolby Atmos, learned by
//!   observation, as no free specification describes TrueHD.
//! - [`opus`] and [`flac`]: Opus's identification header and FLAC's metadata blocks, as Ogg,
//!   Matroska and MP4 (`dOps`, `dfLa`) carry them (RFC 7845, RFC 9639 and their MP4 mappings).
//! - [`vorbis`]: Vorbis's identification header (Xiph's Vorbis I specification).
//! - [`av1`]: AV1 OBUs in both bitstream formats, sequence and frame headers in full, the
//!   reference slots, a stream read a temporal unit at a time for a GPU decoder, and the `av1C`
//!   configuration record (the AV1 specification and its ISO media file format binding, from the
//!   Alliance for Open Media).
//! - [`dolby_vision`]: Dolby Vision's configuration record and transport stream descriptor
//!   (Dolby's specifications for ISO media files and MPEG-2 transport streams), and its RPU
//!   (Dolby's published patents, and observation).
//! - [`lpcm_bluray`]: the header before Blu-ray's LPCM samples, learned by observation, as its
//!   specification isn't free.
//! - [`mpeg2`]: MPEG-2 video's sequence header and extensions, learned by observation, as
//!   ITU-T H.262 is available only behind an account.
//! - [`mpeg4`]: MPEG-4 Part 2 video's layer header and its pictures' types, learned by observation,
//!   as its specification isn't free.
//! - [`vc1`]: VC-1's Advanced profile sequence and entry-point headers, and the Simple and Main
//!   profiles' sequence metadata (SMPTE ST 421:2013, clause 6 and annexes E, J and L).
//! - [`vp8`]: VP8's frame tag, with a key frame's size (RFC 6386).
//! - [`vp9`]: VP9 superframes, frame headers, the reference slots and what else persists from
//!   frame to frame, for a GPU decoder (the VP9 Bitstream & Decoding Process Specification, from
//!   the WebM project).

#![forbid(unsafe_code)]

pub mod aac;
pub mod ac3;
pub mod av1;
pub mod config;
pub mod dolby_vision;
pub mod dts;
pub mod dts_hd;
pub mod dts_uhd;
pub mod eac3;
pub mod esds;
pub mod flac;
pub mod h264;
pub mod hdr;
pub mod hevc;
pub mod latm;
pub mod lpcm_bluray;
pub mod lpcm_dvd;
pub mod mpeg2;
pub mod mpeg4;
pub mod nal;
pub mod opus;
#[cfg(test)]
mod test_bits;
pub mod truehd;
pub mod vc1;
pub mod vorbis;
pub mod vp8;
pub mod vp9;
mod vui;

pub use vui::SignalPlace;

use pieria_bits::BitReader;
use pieria_core::Error;

/// How a video's colours are coded, in the code points of ITU-T H.273 as H.264 and H.265 use
/// them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Colour {
    /// Colour primaries: 1 BT.709, 9 BT.2020; 2 unspecified.
    pub primaries: u8,
    /// Transfer characteristics: 1 BT.709, 16 PQ, 18 HLG; 2 unspecified.
    pub transfer: u8,
    /// Matrix coefficients: 1 BT.709, 9 BT.2020 non-constant; 2 unspecified.
    pub matrix: u8,
    /// Whether samples use the full range rather than the broadcast (limited) one.
    pub full_range: bool,
}

/// An error about a header, whose offset within it isn't tracked.
pub(crate) fn invalid(what: &'static str) -> Error {
    Error::Invalid { at: 0, what }
}

/// The next eight bits as a byte.
pub(crate) fn byte(r: &mut BitReader<'_>) -> Result<u8, Error> {
    Ok(u8::try_from(r.read_bits(8)?).unwrap_or(0))
}

/// A syntax element that must fit in 32 bits.
pub(crate) fn small(value: u64) -> Result<u32, Error> {
    u32::try_from(value).map_err(|_| invalid("a parameter set value too large to be real"))
}
