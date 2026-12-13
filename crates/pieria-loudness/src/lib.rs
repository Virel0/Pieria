//! Loudness by ITU-R BS.1770-4 and EBU R 128, as Melete's ffmpeg runs measured it: integrated
//! loudness, loudness range (EBU Tech 3342), true peak and sample peak, and the ReplayGain 2.0
//! gain and peak they give.
//!
//! A [`Meter`] takes a stream's decoded audio a block at a time, as Pieria's decoders hand it
//! out (`pieria_core::audio`'s planar [`Block`](pieria_core::audio::Block)s and
//! [`FloatBlock`](pieria_core::audio::FloatBlock)s), and gives its [`Loudness`] at any point.
//! Each channel counts by its [`Role`]: front channels at weight 1, surrounds at 1.41, the LFE
//! channel not at all. [`standard_roles`] gives the roles of FLAC's, WAV's and Vorbis's default
//! channel orders. [`Meter::album`] measures several tracks as one, and [`ReplayGain`] turns a
//! measurement into a gain and peak. [`measure_file`] measures an audio stream of any file
//! `pieria-audio` decodes, each channel weighed by its speaker as [`roles`] says.
//!
//! The K-weighting, gating, momentary and short-term windows are the `ebur128` crate's; the
//! loudness range is worked out here from its short-term loudness, the way ffmpeg's `ebur128`
//! filter does, and the true peak by BS.1770's Annex 2 with a filter of Pieria's own.
//! `docs/decisions/loudness.md` says why.

#![forbid(unsafe_code)]

mod file;
mod gain;
mod meter;
mod peak;
mod range;

pub use file::{Each, Found, measure_file, measure_file_threaded, measure_with, roles};
pub use gain::{REFERENCE_LUFS, ReplayGain};
pub use meter::{Loudness, MAX_CHANNELS, Meter, Role, standard_roles};
