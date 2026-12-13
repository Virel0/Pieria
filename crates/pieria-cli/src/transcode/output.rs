//! Where `pieria transcode` writes what it encodes, a segment at a time: HLS segments
//! ([`super::hls`]), or one MP4 ([`super::mp4`]) or Matroska file ([`super::matroska`]).

use std::path::{Path, PathBuf};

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

/// Temporary files a run leaves only where it stops part way: removed when dropped, unless
/// forgotten first, once each is renamed into place or removed on purpose.
#[derive(Debug, Default)]
pub(crate) struct Leftovers(Vec<PathBuf>);

impl Leftovers {
    /// Notes `path`, to be removed unless forgotten.
    pub(crate) fn add(&mut self, path: PathBuf) {
        if !self.0.contains(&path) {
            self.0.push(path);
        }
    }

    /// Forgets `path`: it's in place, or gone.
    pub(crate) fn forget(&mut self, path: &Path) {
        self.0.retain(|p| p != path);
    }
}

impl Drop for Leftovers {
    fn drop(&mut self) {
        for path in &self.0 {
            // Nothing more can be done for a file that can't be removed.
            let _ = std::fs::remove_file(path);
        }
    }
}
