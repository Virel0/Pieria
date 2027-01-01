//! Reading uncompressed PCM audio files, written from their free specifications: WAV (RIFF
//! `WAVE`, with `WAVEFORMATEXTENSIBLE`), RF64 (EBU Tech 3306) and BW64 (ITU-R BS.2088) for files
//! past 4 GiB, and AIFF and AIFF-C (Apple's AIFF 1.3 and AIFF-C).
//!
//! [`read`] reads a file's header into a [`PcmFile`]: how the samples are stored, the channels
//! and their speakers, and where the samples are. [`each_block`] then hands the samples to the
//! caller a block at a time, planar, as every Pieria decoder does: integers as a
//! `pieria_core::audio::Block` of `i32` at the stored width (8, 16, 24 or 32 bits), floats as a
//! `pieria_core::audio::FloatBlock` of `f32`. A [`Decoder`] does the same for PCM from a
//! container, given its encoding, which [`tracks`] finds for Matroska and QuickTime tracks;
//! [`tracks::BluRayDecoder`] decodes Blu-ray's LPCM packets. [`chunks`] lists a file's chunks,
//! for the tags some hold. `docs/decisions/pcm-files.md` says
//! why.

#![forbid(unsafe_code)]

mod aiff;
mod chunks;
mod format;
mod samples;
pub mod tracks;
mod wave;

use std::ops::ControlFlow;

use pieria_core::{Error, Limits, Source, read_exact_at};

pub use chunks::Chunk;
pub use format::{Container, Encoding, PcmFile, wave_order};
pub use samples::{Audio, Decoder};

/// How many bytes of samples to read at once: enough that reading costs little per sample,
/// little enough that a block's buffers stay in the processor's cache.
const READ_BYTES: usize = 128 * 1024;

/// Reads the header of a WAV, RF64, BW64, AIFF or AIFF-C file, within `limits`.
pub fn read<S: Source + ?Sized>(source: &S, limits: &Limits) -> Result<PcmFile, Error> {
    match container(source)? {
        Some(container @ (Container::Aiff | Container::AiffC)) => {
            aiff::read(source, container, limits)
        }
        Some(container) => wave::read(source, container, limits),
        None => Err(unsupported(0, "a file that isn't WAV or AIFF")),
    }
}

/// The chunks of a WAV, RF64, BW64, AIFF or AIFF-C file, in its order, for what it holds beside
/// its sound, such as tags; the sound's contents aren't read. Damage ends the list quietly with
/// what came before, as `limits` do. None for other files.
pub fn chunks<S: Source + ?Sized>(source: &S, limits: &Limits) -> Result<Vec<Chunk>, Error> {
    match container(source) {
        Ok(Some(container)) => chunks::all(source, container, limits),
        Ok(None) | Err(Error::Truncated { .. }) => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

/// The kind of file the 12-byte header of `source` names.
fn container<S: Source + ?Sized>(source: &S) -> Result<Option<Container>, Error> {
    let mut header = [0u8; 12];
    read_exact_at(source, 0, &mut header)?;
    let [a, b, c, d, _, _, _, _, form @ ..] = header;
    Ok(match (&[a, b, c, d], &form) {
        (b"RIFF", b"WAVE") => Some(Container::Wave),
        (b"RF64", b"WAVE") => Some(Container::Rf64),
        (b"BW64", b"WAVE") => Some(Container::Bw64),
        (b"FORM", b"AIFF") => Some(Container::Aiff),
        (b"FORM", b"AIFC") => Some(Container::AiffC),
        _ => None,
    })
}

/// Reads the samples of the file `file` describes, calling `each` with every block in order
/// until they end or `each` says to stop, within `limits`, and says how many samples per
/// channel it read. A file cut short ends where its last whole frame does.
pub fn each_block<S: Source + ?Sized>(
    source: &S,
    file: &PcmFile,
    limits: &Limits,
    mut each: impl FnMut(&Audio) -> Result<ControlFlow<()>, Error>,
) -> Result<u64, Error> {
    let frame = file.frame_bytes();
    let per_read = (READ_BYTES / frame.max(1)).max(1);
    let mut raw = vec![0u8; limits.allocation((per_read * frame) as u64, file.data_at)?];
    let mut decoder = Decoder::new(file.encoding, file.channels, file.sample_rate, *limits);
    let mut done = 0u64;
    while done < file.frames {
        let frames = usize::try_from(file.frames - done).map_or(per_read, |n| n.min(per_read));
        let bytes = raw.get_mut(..frames * frame).unwrap_or_default();
        let at = file
            .data_at
            .saturating_add(done.saturating_mul(frame as u64));
        read_exact_at(source, at, bytes)?;
        let block = decoder.decode(bytes)?;
        done += frames as u64;
        if each(&block)?.is_break() {
            break;
        }
    }
    Ok(done)
}

/// How many whole frames of `frame` bytes the `size` bytes of samples at `at` hold, as far as
/// the source goes: a file cut short, or whose writer never filled in the size, holds what it
/// has.
fn data_frames<S: Source + ?Sized>(source: &S, at: u64, size: u64, frame: u64) -> u64 {
    let available = source.size().map_or(size, |end| end.saturating_sub(at));
    size.min(available) / frame.max(1)
}

fn invalid(at: u64, what: &'static str) -> Error {
    Error::Invalid { at, what }
}

fn unsupported(at: u64, what: &'static str) -> Error {
    Error::Unsupported { at, what }
}

#[cfg(test)]
mod tests;
