//! Where `pieria transcode` writes what it encodes, a segment at a time: HLS segments
//! ([`super::hls`]), or one MP4 ([`super::mp4`]) or Matroska file ([`super::matroska`]).

use super::audio::AudioSetup;
use super::hls::{Segment, VideoSetup};
use super::units::ParameterSets;
use crate::Failure;

/// A place segments are written, from the encoding thread.
pub(crate) trait Output: Send {
    /// Says what the streams are, before the first segment.
    fn set_streams(&mut self, video: VideoSetup, audio: Option<AudioSetup>);
    /// Writes `segment`, its pictures coded with `sets`.
    fn write(&mut self, segment: &Segment<'_>, sets: &ParameterSets) -> Result<(), Failure>;
    /// Finishes what's been written.
    fn finish(self: Box<Self>) -> Result<(), Failure>;
}
