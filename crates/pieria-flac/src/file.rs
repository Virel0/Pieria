//! Native FLAC files (RFC 9639, 6 and 8): the `fLaC` marker, the metadata blocks with
//! STREAMINFO first, then frames, found by their sync code and checked by their CRCs. ID3v2 tags
//! before the marker are stepped over.

use std::ops::ControlFlow;

use pieria_core::{Error, Limits, Source, read_exact_at};
use pieria_headers::flac::{MARKER, STREAMINFO, StreamInfo, parse_stream_info};

use crate::frame::{Block, FrameDecoder, shifted};
use crate::md5::{BlockMd5, Md5};
use crate::window::Window;

/// What a FLAC file's start says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlacFile {
    /// The stream's STREAMINFO.
    pub info: StreamInfo,
    /// The metadata blocks after STREAMINFO, padding aside, in the file's order.
    pub metadata: Vec<Metadata>,
    /// Where the first frame starts, in bytes from the start of the file.
    pub audio_at: u64,
}

/// A metadata block other than STREAMINFO, where it is in the file, for a host to read if it
/// wants: Vorbis comments (type 4) for tags, pictures (6) for cover art.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Metadata {
    /// Its type (RFC 9639, 8.1): 2 application, 3 seek table, 4 Vorbis comment, 5 cuesheet,
    /// 6 picture, 7 to 126 reserved.
    pub kind: u8,
    /// Where its contents start, in bytes from the start of the file.
    pub at: u64,
    /// Its contents' length in bytes.
    pub len: u32,
}

/// What [`each_block`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Decoded {
    /// Samples per channel decoded.
    pub samples: u64,
    /// Bytes skipped between frames, looking for the next: 0 in a sound file.
    pub skipped: u64,
    /// How the decoded audio compares with STREAMINFO's MD5.
    pub md5: Md5Check,
}

/// How decoded audio compares with the MD5 checksum in STREAMINFO.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Md5Check {
    /// Every sample was decoded and the checksums match: the audio is exactly what was encoded.
    Matches,
    /// Every sample was decoded and the checksums differ.
    Differs,
    /// STREAMINFO holds no checksum (all zeros).
    NotStored,
    /// Not checked: not asked for, or decoding stopped early.
    NotChecked,
}

/// Reads a FLAC file's marker and metadata blocks, within `limits`.
pub fn read<S: Source + ?Sized>(source: &S, limits: &Limits) -> Result<FlacFile, Error> {
    let start = after_id3v2(source, limits)?;
    let mut marker = [0u8; 4];
    read_exact_at(source, start, &mut marker)?;
    if marker != MARKER {
        return Err(invalid(start, "a FLAC file without its marker"));
    }
    let mut info = None;
    let mut metadata = Vec::new();
    let mut at = start + 4;
    loop {
        let mut header = [0u8; 4];
        read_exact_at(source, at, &mut header)?;
        let [flags, l0, l1, l2] = header;
        let (kind, last) = (flags & 0x7F, flags & 0x80 != 0);
        let len = u32::from_be_bytes([0, l0, l1, l2]);
        let contents = at + 4;
        match (kind, info.is_some()) {
            (127, _) => return Err(invalid(at, "the forbidden metadata block type 127")),
            (STREAMINFO, false) => info = Some(stream_info(source, contents, len)?),
            (STREAMINFO, true) => return Err(invalid(at, "a second STREAMINFO block")),
            (_, false) => return Err(invalid(at, "metadata that doesn't start with STREAMINFO")),
            (1, true) => {}
            (_, true) => {
                limits.elements(metadata.len() as u64 + 1, at)?;
                metadata.push(Metadata {
                    kind,
                    at: contents,
                    len,
                });
            }
        }
        at = contents + u64::from(len);
        if last {
            break;
        }
    }
    let info = info.ok_or(invalid(4, "no STREAMINFO block"))?;
    Ok(FlacFile {
        info,
        metadata,
        audio_at: at,
    })
}

/// Where a FLAC file's marker should be: after the ID3v2 tags some taggers put before it,
/// though RFC 9639 doesn't allow them. Each tag (ID3v2.4, 3.1, and ID3v2.3, 3.1) is a 10-byte
/// header, `ID3`, two version bytes, flags and a size of 28 bits in 4 bytes of 7 each, then that
/// many bytes, then a 10-byte footer if ID3v2.4's footer flag is set.
fn after_id3v2<S: Source + ?Sized>(source: &S, limits: &Limits) -> Result<u64, Error> {
    let (mut at, mut tags) = (0u64, 0u64);
    loop {
        let mut header = [0u8; 10];
        match read_exact_at(source, at, &mut header) {
            Ok(()) => {}
            Err(Error::Truncated { .. }) => return Ok(at),
            Err(e) => return Err(e),
        }
        let [b'I', b'D', b'3', major, minor, flags, size @ ..] = header else {
            return Ok(at);
        };
        if major == 0xFF || minor == 0xFF || size.iter().any(|b| b & 0x80 != 0) {
            return Err(invalid(at, "an ID3v2 tag header out of shape"));
        }
        tags += 1;
        limits.elements(tags, at)?;
        let len = size.iter().fold(0u64, |len, &b| len << 7 | u64::from(b));
        let footer = if major >= 4 && flags & 0x10 != 0 {
            10
        } else {
            0
        };
        at += 10 + len + footer;
    }
}

/// The STREAMINFO block of `len` bytes whose contents start at byte `at`.
fn stream_info<S: Source + ?Sized>(source: &S, at: u64, len: u32) -> Result<StreamInfo, Error> {
    if len < 34 {
        return Err(invalid(at, "a STREAMINFO block shorter than 34 bytes"));
    }
    let mut data = [0u8; 34];
    read_exact_at(source, at, &mut data)?;
    parse_stream_info(&data).map_err(|e| shifted_to(e, at))
}

/// Decodes every frame of the FLAC file `file` describes, calling `each` with every block of
/// audio in order until the file ends or `each` says to stop, within `limits`. With
/// `verify_md5`, the audio is checked against STREAMINFO's MD5 as it goes, which costs time.
///
/// Frames follow one another. Where the next doesn't start where one ended (junk, or a tag
/// another program appended), the bytes up to the next frame are skipped and counted; a frame
/// is only taken there if both its CRCs match. A frame where one was due that doesn't decode is
/// an error, as is a frame whose channels, bit depth or sample rate differ from STREAMINFO's.
/// Decoding stops once STREAMINFO's sample count, when given, is reached.
pub fn each_block<S: Source + ?Sized>(
    source: &S,
    file: &FlacFile,
    limits: &Limits,
    verify_md5: bool,
    mut each: impl FnMut(&Block) -> Result<ControlFlow<()>, Error>,
) -> Result<Decoded, Error> {
    run(source, file, limits, verify_md5, &mut NoneAhead, &mut each)
}

/// Frames other threads decoded ahead of the loop in [`run`], which it takes in place of
/// decoding them itself where they fit.
pub(crate) trait Ahead {
    /// The frame decoded from byte `at` of the file on, and how many bytes it took, if one was
    /// and it decoded and matched the stream.
    fn frame(&mut self, at: u64) -> Option<(Block<'_>, usize)>;
}

/// No frames decoded ahead: everything is decoded in the loop.
pub(crate) struct NoneAhead;

impl Ahead for NoneAhead {
    fn frame(&mut self, _: u64) -> Option<(Block<'_>, usize)> {
        None
    }
}

/// [`each_block`]'s loop, taking frames from `ahead` where it has them. A frame decoded ahead
/// from the bytes at `at` is what decoding the window there would give, as a frame that decodes
/// depends on its own bytes alone; one the window doesn't yet hold in full is decoded here, so
/// the window grows, or fails to, as it would without threads.
pub(crate) fn run<S: Source + ?Sized>(
    source: &S,
    file: &FlacFile,
    limits: &Limits,
    verify_md5: bool,
    ahead: &mut impl Ahead,
    each: &mut impl FnMut(&Block) -> Result<ControlFlow<()>, Error>,
) -> Result<Decoded, Error> {
    let info = file.info;
    let mut decoder = FrameDecoder::new(Some(info), *limits);
    let mut window = Window::new(source, file.audio_at, limits);
    let mut md5 = verify_md5.then(Md5::new);
    let (mut samples, mut skipped) = (0u64, 0u64);
    // Whether a frame should start where the window is: at the first, or after another.
    let mut due = true;
    while info.total_samples.is_none_or(|total| samples < total) {
        window.fill()?;
        let data = window.data();
        if data.is_empty() {
            break;
        }
        let at = window.position();
        let result = match ahead.frame(at) {
            Some((block, len)) if len <= data.len() => Ok((block, len)),
            _ => decoder
                .decode(data)
                .and_then(|(block, len)| matches_stream(&block, &info).map(|()| (block, len))),
        };
        match result {
            Ok((block, len)) => {
                if let Some(md5) = md5.as_mut() {
                    block.update_md5(md5);
                }
                samples += block.len as u64;
                window.advance(len);
                due = true;
                if each(&block)?.is_break() {
                    return Ok(Decoded {
                        samples,
                        skipped,
                        md5: Md5Check::NotChecked,
                    });
                }
            }
            Err(Error::Truncated { .. }) if !window.at_end() => window.grow()?,
            Err(e) if due && starts_frame(data) => return Err(shifted_to(e, at)),
            Err(_) => {
                // Not a frame here: on to the next byte that could start one.
                let step = next_sync(data);
                skipped += step as u64;
                window.advance(step);
                due = false;
            }
        }
    }
    let md5 = match md5.map(Md5::finish) {
        _ if info.md5 == [0; 16] => Md5Check::NotStored,
        Some(digest) if digest == info.md5 => Md5Check::Matches,
        Some(_) => Md5Check::Differs,
        None => Md5Check::NotChecked,
    };
    Ok(Decoded {
        samples,
        skipped,
        md5,
    })
}

/// Whether `data` starts with a frame's sync code (RFC 9639, 9.1).
pub(crate) fn starts_frame(data: &[u8]) -> bool {
    matches!(data, [0xFF, second, ..] if second & 0xFE == 0xF8)
}

/// An error that happened in a frame starting at byte `at` of the file, placed in the file.
fn shifted_to(e: Error, at: u64) -> Error {
    shifted(e, usize::try_from(at).unwrap_or(usize::MAX))
}

/// Whether `block` has STREAMINFO's channels, bit depth and sample rate, as Pieria asks of every
/// frame of a file.
pub(crate) fn matches_stream(block: &Block, info: &StreamInfo) -> Result<(), Error> {
    let rate_matches = info.sample_rate == 0 || block.sample_rate == info.sample_rate;
    if block.channels != info.channels || block.bits_per_sample != info.bits_per_sample {
        return Err(Error::Unsupported {
            at: 3,
            what: "a frame whose channels or bit depth differ from STREAMINFO's",
        });
    }
    if !rate_matches {
        return Err(Error::Unsupported {
            at: 2,
            what: "a frame whose sample rate differs from STREAMINFO's",
        });
    }
    Ok(())
}

/// How far to step through `data` to the next byte that could start a frame: a 0xFF after the
/// first byte, or the end.
pub(crate) fn next_sync(data: &[u8]) -> usize {
    data.iter()
        .skip(1)
        .position(|&b| b == 0xFF)
        .map_or(data.len(), |i| i + 1)
}

fn invalid(at: u64, what: &'static str) -> Error {
    Error::Invalid { at, what }
}

#[cfg(test)]
mod tests;
