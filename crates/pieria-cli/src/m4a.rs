//! Writing an M4A file as `pieria convert` makes one: the file type, then the frames as they
//! come, after room for the media data box's header; once the last frame is in, the frames are
//! moved up by the movie box's size, from the end back, and the movie box goes before them, as
//! ffmpeg's `+faststart` leaves its files (`docs/decisions/audio-conversion.md`).

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};

use pieria_fmp4::{Samples, Tag, TrackSetup, audio_file_type, audio_movie};

use crate::Failure;

/// The bytes moved at a time when the frames move up.
const MOVE: usize = 1 << 20;

/// An M4A file being written.
pub(crate) struct M4a {
    file: File,
    /// Where the frames start now, after the file type and room for an 8-byte header.
    data_at: u64,
    /// Each frame's size, and their total.
    sizes: Vec<u32>,
    bytes: u64,
    /// The roll group the samples belong to, if any.
    roll: Option<i16>,
}

impl M4a {
    /// Starts the file in `file`, which must be empty.
    pub(crate) fn new(mut file: File) -> Result<Self, Failure> {
        let ftyp = audio_file_type();
        file.write_all(&ftyp).map_err(write_failed)?;
        file.write_all(&[0; 8]).map_err(write_failed)?;
        Ok(Self {
            file,
            data_at: ftyp.len() as u64 + 8,
            sizes: Vec::new(),
            bytes: 0,
            roll: None,
        })
    }

    /// Appends a frame.
    pub(crate) fn frame(&mut self, data: &[u8]) -> Result<(), Failure> {
        self.file.write_all(data).map_err(write_failed)?;
        self.sizes
            .push(u32::try_from(data.len()).unwrap_or(u32::MAX));
        self.bytes += data.len() as u64;
        Ok(())
    }

    /// Frames written so far.
    pub(crate) fn frames(&self) -> usize {
        self.sizes.len()
    }

    /// Puts every sample in a roll group of `roll` (`Samples::roll`), as ffmpeg does for AAC.
    pub(crate) fn roll(&mut self, roll: i16) {
        self.roll = Some(roll);
    }

    /// Bytes of frames written so far.
    pub(crate) fn bytes(&self) -> u64 {
        self.bytes
    }

    /// Ends the file: the movie box for `track`, whose frames last `frame_length` ticks each
    /// but the last, which lasts `last_length`, the first `priming` ticks an encoder's priming
    /// the edit list skips, with `tags`, before the frames.
    pub(crate) fn finish(
        mut self,
        track: &TrackSetup,
        frame_length: u32,
        last_length: u32,
        priming: u32,
        tags: &[Tag],
    ) -> Result<(), Failure> {
        let samples = Samples {
            sizes: &self.sizes,
            frame_length,
            last_length,
            priming,
            roll: self.roll,
        };
        let ftyp = self.data_at - 8;
        // A media data box past 4 GiB takes a 64-bit size, and 8 more bytes of header.
        let header = if self.bytes + 8 > u64::from(u32::MAX) {
            16
        } else {
            8
        };
        // The movie box's size depends on where the frames go only once their offsets pass 32
        // bits; a second try settles it.
        let mut moov = Vec::new();
        for _ in 0..2 {
            let at = ftyp + moov.len() as u64 + header;
            moov = audio_movie(track, &samples, at, tags).map_err(crate::failure)?;
        }
        let shift = moov.len() as u64 + header - 8;
        self.move_up(shift).map_err(write_failed)?;
        let mut head = moov;
        if header == 16 {
            head.extend_from_slice(&1u32.to_be_bytes());
            head.extend_from_slice(b"mdat");
            head.extend_from_slice(&(self.bytes + 16).to_be_bytes());
        } else {
            head.extend_from_slice(&((self.bytes + 8) as u32).to_be_bytes());
            head.extend_from_slice(b"mdat");
        }
        self.file
            .seek(SeekFrom::Start(ftyp))
            .and_then(|_| self.file.write_all(&head))
            .and_then(|()| self.file.flush())
            .map_err(write_failed)
    }

    /// Moves the frames `shift` bytes further into the file, from the end back, so nothing is
    /// overwritten before it has moved.
    fn move_up(&mut self, shift: u64) -> io::Result<()> {
        let mut buffer = vec![0u8; MOVE];
        let mut end = self.data_at + self.bytes;
        while end > self.data_at {
            let take = (end - self.data_at).min(MOVE as u64);
            let from = end - take;
            let piece = buffer.get_mut(..take as usize).unwrap_or_default();
            self.file.seek(SeekFrom::Start(from))?;
            self.file.read_exact(piece)?;
            self.file.seek(SeekFrom::Start(from + shift))?;
            self.file.write_all(piece)?;
            end = from;
        }
        Ok(())
    }
}

fn write_failed(e: io::Error) -> Failure {
    Failure::new(1, format!("can't write the output: {}", e.kind()))
}
