//! Reading the bit-packed headers of video and audio streams ([`BitReader`], with the
//! exp-Golomb codes of H.264 and HEVC), and the CRCs containers protect their data with
//! ([`crc32_ieee`] for Matroska, [`crc32_mpeg2`] for MPEG-TS, [`crc32_ogg`] for Ogg).

#![forbid(unsafe_code)]

mod crc;
mod reader;

pub use crc::{crc32_ieee, crc32_ieee_after, crc32_mpeg2, crc32_ogg};
pub use reader::BitReader;
