//! Running a decoder over the input, and handing a stream over from Vulkan Video to NVDEC: where
//! Vulkan Video stops partway because the driver failed a frame, or can't decode the stream at
//! all, the stream is decoded again from its start through NVDEC, and the frames already written
//! are passed over. Both decode every frame as libdav1d does, so the output goes on where it
//! stopped (docs/decisions/nvdec.md).

use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use pieria_gpu::decode::{DecodeError, Frame};

use super::{CHUNK, Sink, failure, y4m};
use crate::Failure;

/// Whether NVDEC may take a stream over from the decoder that stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Handover {
    /// No: the stream or the output is at fault, or the decoder was NVDEC already.
    No,
    /// Yes: Vulkan Video's driver failed a frame or stopped answering.
    Always,
    /// Only if no frame was written: Vulkan Video can't decode the stream here.
    BeforeFrames,
}

/// Why a decoder stopped, whether NVDEC may take the stream over, and whether what was written
/// is removed.
pub(crate) struct Stopped {
    pub(crate) failure: Failure,
    pub(crate) handover: Handover,
    /// Whether `gpu-decode` removes its output: a decoder on the processor refused a picture it
    /// doesn't decode, which may come part way, after frames were written
    /// (docs/decisions/h264-cpu-path.md).
    pub(crate) discard_output: bool,
}

impl From<Failure> for Stopped {
    fn from(failure: Failure) -> Self {
        Self {
            failure,
            handover: Handover::No,
            discard_output: false,
        }
    }
}

impl Stopped {
    /// Why Vulkan Video's AV1 decoder stopped.
    pub(crate) fn vulkan_av1(e: DecodeError) -> Self {
        let handover = match e {
            DecodeError::Failed(_) | DecodeError::Vulkan(..) | DecodeError::Timeout => {
                Handover::Always
            }
            DecodeError::NoVulkan(_) | DecodeError::Unsupported(_) => Handover::BeforeFrames,
            DecodeError::Limit(_) | DecodeError::Write(_) | DecodeError::Internal(_) => {
                Handover::No
            }
        };
        Self {
            failure: failure(e),
            handover,
            discard_output: false,
        }
    }

    /// Whether NVDEC takes the stream over once `written` frames have been written.
    pub(crate) fn nvdec_takes_over(&self, written: u64) -> bool {
        match self.handover {
            Handover::Always => true,
            Handover::BeforeFrames => written == 0,
            Handover::No => false,
        }
    }
}

/// What decodes a stream a unit at a time: a GPU decoder, or a test's.
pub(crate) trait Backend {
    /// Takes the next unit, handing frames to `sink` as they come.
    fn push(&mut self, unit: &[u8], sink: &mut Sink<'_>) -> Result<(), Stopped>;
    /// Ends the stream, handing on the frames left.
    fn finish(&mut self, sink: &mut Sink<'_>) -> Result<(), Stopped>;
}

/// Feeds `first`, then each unit `next` reads, to `backend`, handing on to `sink` the frames it
/// puts out after its first `skip`; gives how many it put out, those passed over included.
pub(crate) fn feed(
    backend: &mut dyn Backend,
    first: Option<Vec<u8>>,
    next: &mut dyn FnMut() -> Result<Option<Vec<u8>>, Failure>,
    skip: u64,
    sink: &mut Sink<'_>,
) -> Result<u64, Stopped> {
    let mut seen = 0_u64;
    let mut skipping = |frame: &Frame<'_>| {
        seen += 1;
        if seen > skip { sink(frame) } else { Ok(()) }
    };
    let mut unit = first;
    while let Some(data) = unit.take() {
        backend.push(&data, &mut skipping)?;
        unit = next()?;
    }
    backend.finish(&mut skipping)?;
    Ok(seen)
}

/// Where the frames are written: raw, or as YUV4MPEG2 for a name ending `.y4m`, kept across a
/// handover so the output goes on.
pub(crate) struct Output {
    file: BufWriter<File>,
    path: PathBuf,
    y4m: Option<y4m::Writer>,
    /// The frames written.
    pub(crate) written: u64,
    /// The time spent writing them.
    pub(crate) writing: Duration,
}

impl Output {
    pub(crate) fn create(name: &Path) -> Result<Self, Failure> {
        let file = File::create(name)
            .map_err(|e| Failure::new(1, format!("can't create the output: {}", e.kind())))?;
        let y4m = name
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("y4m"));
        Ok(Self {
            file: BufWriter::with_capacity(CHUNK, file),
            path: name.to_path_buf(),
            y4m: y4m.then(y4m::Writer::new),
            written: 0,
            writing: Duration::ZERO,
        })
    }

    /// Whether frames go out as YUV4MPEG2.
    pub(crate) fn is_y4m(&self) -> bool {
        self.y4m.is_some()
    }

    pub(crate) fn write(&mut self, frame: &Frame<'_>) -> io::Result<()> {
        let start = Instant::now();
        match self.y4m.as_mut() {
            Some(w) => w.write(&mut self.file, frame)?,
            None => self.file.write_all(frame.data)?,
        }
        self.writing += start.elapsed();
        self.written += 1;
        Ok(())
    }

    /// Removes what was written, where the output is a regular file: not a device or a pipe,
    /// whose bytes are gone already.
    pub(crate) fn discard(self) {
        let Self { file, path, .. } = self;
        drop(file);
        if std::fs::metadata(&path).is_ok_and(|m| m.is_file()) {
            // Nothing more can be done if this fails: the decoder's failure is reported.
            let _ = std::fs::remove_file(&path);
        }
    }

    pub(crate) fn flush(&mut self) -> Result<(), Failure> {
        self.file
            .flush()
            .map_err(|e| Failure::new(1, format!("can't write the output: {}", e.kind())))
    }
}

#[cfg(test)]
mod tests;
