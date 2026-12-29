//! Writing MP4: fragmented MP4 for HLS, the init segment (`init.mp4`) and the media fragments
//! that follow it, as ffmpeg's HLS muxer writes them with fMP4 segments, no edit list and no
//! segment index; and whole audio files.
//!
//! [`init_segment`] writes a file type box and a movie box with each track's headers and sample
//! description, its sample tables empty and a movie extends box marking it fragmented.
//! [`fragment`] writes one fragment: a segment type box, a movie fragment with each track's
//! samples' durations, sizes, composition offsets and key frame flags, and the samples' data.
//! Each fragment carries its tracks' real decode times, so fragments can be made in any order
//! and by separate runs, and still line up.
//!
//! The headers come from Apple's QuickTime File Format, the sample descriptions from 3GPP TS
//! 26.244 and ETSI TS 102 366. The boxes only ISO's paid standard defines (the movie extends,
//! movie fragment, track fragment and track run boxes) are laid out as observed in ffmpeg's
//! output, in forms `pieria-mp4` reads: `docs/observations/fmp4-writing.md` records what was
//! observed, `docs/decisions/fmp4-writer.md` the rules.
//!
//! [`audio_file_type`] and [`audio_movie`] write a whole audio file's boxes instead, not
//! fragmented, as ffmpeg's `ipod` muxer writes music: its sample tables find every frame in one
//! media data box, and its tags follow (`docs/observations/m4a-writing.md`).
//!
//! [`file_type`] and [`whole_movie`] write a whole file of several tracks, video among them, as
//! ffmpeg's `mp4` muxer writes one with `+faststart`, the samples in chunks the caller lays out.
//!
//! [`setup`] builds the configuration boxes the sample descriptions take from what Matroska
//! and AC-3 frames carry instead.
//!
//! Only bytes are made here: what to put in each fragment, and where to write it, is the
//! caller's.

#![forbid(unsafe_code)]

mod boxes;
mod entry;
mod fragment;
mod init;
mod movie;
pub mod setup;
mod whole;

pub use entry::{AudioCodec, DolbyVision, ExtraBox, SampleEntry, VideoCodec};
pub use fragment::{Sample, TrackRun, fragment, fragment_into};
pub use init::{TrackSetup, init_segment, init_segment_shown};
pub use movie::{Samples, Tag, audio_file_type, audio_movie};
pub use whole::{MOVIE_TIMESCALE, WholeTrack, file_type, whole_movie, whole_movie_shown};

#[cfg(test)]
mod testing;
