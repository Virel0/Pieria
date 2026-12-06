//! Writing the MP3 file: the ID3v2.4 tag and room for the Info frame first, then the frames as
//! they come; once the last is in, the Info frame and the tag's gapless comment are written in
//! the room left for them, as they need the frame count and the padding.

use std::fs::File;
use std::io::{BufWriter, Seek, SeekFrom, Write};

use pieria_core::Error;
use pieria_mp3::encoder::Settings;
use pieria_mp3::encoder::info::{self, ENCODER_DELAY, Stream};

use super::id3::{self, Tag};
use crate::Failure;

/// The file being written.
pub(super) struct Output {
    file: BufWriter<File>,
    tag: Tag,
    /// Where the Info frame goes, once the tag is written.
    info_at: Option<u64>,
    /// Each frame's bytes.
    sizes: Vec<u32>,
    failed: Option<Failure>,
}

fn write_failed(e: &std::io::Error) -> Failure {
    Failure::new(1, format!("can't write the output: {}", e.kind()))
}

impl Output {
    /// A file to be written to `file`, which must be empty, with `tags` (names as ffmpeg's
    /// metadata has them).
    pub(super) fn new(file: File, tags: &[(String, String)]) -> Self {
        Self {
            file: BufWriter::with_capacity(1 << 20, file),
            tag: id3::tag(tags),
            info_at: None,
            sizes: Vec::new(),
            failed: None,
        }
    }

    /// Writes the tag and leaves room for the Info frame of a stream coded with `settings`.
    pub(super) fn start(&mut self, settings: &Settings) -> Result<(), Failure> {
        self.file
            .write_all(&self.tag.bytes)
            .map_err(|e| write_failed(&e))?;
        let room = vec![0u8; info::length(settings)];
        self.file.write_all(&room).map_err(|e| write_failed(&e))?;
        self.info_at = Some(self.tag.bytes.len() as u64);
        Ok(())
    }

    /// Appends a frame; a failure is kept for [`failure`](Output::failure), and stops the job.
    pub(super) fn frame(&mut self, frame: &[u8]) -> Result<(), Error> {
        self.sizes
            .push(u32::try_from(frame.len()).unwrap_or(u32::MAX));
        self.file.write_all(frame).map_err(|e| {
            self.failed = Some(write_failed(&e));
            Error::Thread
        })
    }

    /// Why writing failed, if it did.
    pub(super) fn failure(&mut self) -> Option<Failure> {
        self.failed.take()
    }

    /// Fills in the Info frame and the gapless comment for a stream coded with `settings` from
    /// `samples` samples per channel, and flushes the file.
    pub(super) fn end(mut self, settings: &Settings, samples: u64) -> Result<(), Failure> {
        let Some(info_at) = self.info_at else {
            return Ok(());
        };
        let stream = Stream {
            frames: std::mem::take(&mut self.sizes),
            samples,
        };
        let frame = info::frame(settings, &stream);
        let total = stream.frames.len() as u64 * settings.frame_samples() as u64;
        let padding = total.saturating_sub(ENCODER_DELAY as u64 + samples);
        let smpb = id3::gapless(ENCODER_DELAY as u64, padding, samples);
        let file = &mut self.file;
        let mut put = |at: u64, bytes: &[u8]| -> std::io::Result<()> {
            file.seek(SeekFrom::Start(at))?;
            file.write_all(bytes)
        };
        put(info_at, &frame)
            .and_then(|()| put(self.tag.gapless_at as u64, &smpb))
            .and_then(|()| self.file.flush())
            .map_err(|e| write_failed(&e))
    }
}
