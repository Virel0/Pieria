//! Where `pieria transcode` writes what it encodes, a segment at a time: HLS segments
//! ([`super::hls`]), or one MP4 ([`super::mp4`]) or Matroska file ([`super::matroska`]).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use super::audio::AudioSetup;
use super::hls::{Segment, VideoSetup};
use super::setup::Described;
use super::units::ParameterSets;
use crate::Failure;

/// A place segments are written, from the encoding thread.
pub(crate) trait Output: Send {
    /// Says what the streams are, before the first segment.
    fn set_streams(&mut self, video: VideoSetup, audio: Option<AudioSetup>);
    /// Says how much sooner than they're shown in turn the video's pictures are to be decoded, so
    /// that a decoder may show them in order ([`super::order::delay`]), before the first segment:
    /// not at all unless said, as where pictures are coded in the order shown.
    fn set_delay(&mut self, _ns: i64) {}
    /// Says what the pictures' samples stand for, before the first segment, for a container that
    /// gives the light of HDR10.
    fn set_described(&mut self, _described: Described) {}
    /// Writes `segment`, its pictures coded with `sets`.
    fn write(&mut self, segment: &Segment<'_>, sets: &ParameterSets) -> Result<(), Failure>;
    /// Finishes what's been written.
    fn finish(self: Box<Self>) -> Result<(), Failure>;
}

/// An output, and whether anything was written to it.
pub(crate) struct Noted<'a> {
    pub(crate) output: Box<dyn Output + 'a>,
    /// Set before the first segment is written.
    pub(crate) written: &'a AtomicBool,
}

impl Output for Noted<'_> {
    fn set_streams(&mut self, video: VideoSetup, audio: Option<AudioSetup>) {
        self.output.set_streams(video, audio);
    }

    fn set_delay(&mut self, ns: i64) {
        self.output.set_delay(ns);
    }

    fn set_described(&mut self, described: Described) {
        self.output.set_described(described);
    }

    fn write(&mut self, segment: &Segment<'_>, sets: &ParameterSets) -> Result<(), Failure> {
        self.written.store(true, Ordering::Relaxed);
        self.output.write(segment, sets)
    }

    fn finish(self: Box<Self>) -> Result<(), Failure> {
        self.output.finish()
    }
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
            let _ = crate::locked::remove_file(path);
        }
    }
}
