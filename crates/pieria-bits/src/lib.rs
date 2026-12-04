//! Reading the bit-packed headers of video and audio streams ([`BitReader`], with the
//! exp-Golomb codes of H.264 and HEVC), and the CRCs containers protect their data with
//! ([`crc32_ieee`] for Matroska, [`crc32_mpeg2`] for MPEG-TS).

#![forbid(unsafe_code)]

mod crc;
mod reader;

pub use crc::{crc32_ieee, crc32_mpeg2};
pub use reader::BitReader;
