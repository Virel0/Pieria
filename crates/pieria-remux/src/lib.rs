//! Copying a file's video and audio, frame for frame, into HLS segments that start at its
//! keyframes, as Melete's remux job has ffmpeg do: the frames of a video and an audio track of a
//! Matroska or MP4 file, on the file's timeline, with decode times worked out where Matroska
//! stores none, put into the segments that start at chosen keyframes.

#![forbid(unsafe_code)]

mod decode_times;
mod input;
mod segments;

pub use decode_times::DecodeTimes;
pub use input::{Clock, File, Packet, Role, Start, Tracks, clocks, each_packet, start_at};
pub use segments::Segmenter;
