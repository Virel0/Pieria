//! Reading AVI files, written from Microsoft's AVI RIFF File Reference (with its pages on
//! `AVIMAINHEADER`, `AVISTREAMHEADER`, `AVIOLDINDEX`, `BITMAPINFOHEADER` and `WAVEFORMATEX`) and
//! the OpenDML AVI File Format Extensions 1.02, which take AVI past 1 GB.
//!
//! [`read`] walks the file's RIFF parts (`AVI `, then any `AVIX`) and reads its header list
//! whole, within the [`Limits`]: the main header, each stream's header, format, name, video
//! properties and OpenDML index, and OpenDML's total frame count. The `movi` lists holding the
//! data are only noted. [`read_index`] then finds every data chunk of every stream, from
//! OpenDML's indexes, `idx1`, or a walk of the data; [`each_chunk`] reads them in the file's
//! order, each placed on its stream's clock ([`Timeline`]), and [`is_keyframe`] tells keyframes
//! from their data where a file has no index. [`FrameOrder`] works out when H.264, HEVC and MPEG-4
//! Part 2 frames are shown, which AVI doesn't store, [`Unpacker`] takes DivX's packed chunks apart,
//! and [`keyframes`] lists a stream's keyframes with those times. Some values the documents name without giving were learned from
//! ffmpeg's files, as `docs/observations/avi.md` records.

#![forbid(unsafe_code)]

mod chunks;
mod codec;
mod fields;
mod format;
mod header;
mod index;
mod info;
mod keyframes;
mod opendml;
mod order;
mod riff;

use pieria_core::{Buffered, Error, Limits, Source};

pub use chunks::{Chunk, Timeline, each_chunk, read_chunk};
pub use codec::{VideoCodec, frames_in_chunk, holds_b_frame, is_keyframe, video_codec};
pub use format::{BitmapInfo, Extensible, WaveFormat, bitmap_info, wave_format};
pub use header::{Format, MainHeader, Stream, StreamKind, VideoProperties};
pub use index::{Entry, Index, IndexKind, read_index};
pub use keyframes::{Keyframe, keyframes, parameter_sets};
pub use order::{FrameOrder, H264Order, HevcOrder, Mpeg4Order, Unpacked, Unpacker};
pub use riff::FourCc;

use riff::{Header, header, list_type};

/// What an AVI file holds, as far as Pieria reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Avi {
    /// The main header.
    pub main: MainHeader,
    /// OpenDML's count of the file's frames over all its RIFF parts (`dmlh`), if it has one.
    pub total_frames: Option<u32>,
    /// The streams, in the order the header lists them: data chunk codes number them from 0.
    pub streams: Vec<Stream>,
    /// Whether the file is cut short: its last RIFF part says it runs past the source's end.
    pub cut_short: bool,
    /// What the file says of itself in its `INFO` list: each text by its code, such as `INAM`, the
    /// title, in the file's order.
    pub info: Vec<(FourCc, String)>,
    /// The `movi` lists, one per RIFF part.
    movi: Vec<Movi>,
    /// The `idx1` chunk, if the first RIFF part has one.
    idx1: Option<Header>,
}

/// Where a `movi` list is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Movi {
    /// Its `LIST` header.
    list_at: u64,
    /// Its first chunk, after its type.
    data_at: u64,
    /// Where it ends, or the file does if that's sooner.
    end: u64,
}

/// Reads the AVI file in `source`, within `limits`.
pub fn read<S: Source + ?Sized>(source: &S, limits: &Limits) -> Result<Avi, Error> {
    let source = Buffered::new(source);
    let riff = header(&source, 0)?;
    if &riff.id != b"RIFF" || list_type(&source, &riff)? != *b"AVI " {
        return Err(Error::Unsupported {
            at: 0,
            what: "a file that isn't AVI",
        });
    }
    let mut avi = Avi {
        main: MainHeader::default(),
        total_frames: None,
        streams: Vec::new(),
        cut_short: false,
        info: Vec::new(),
        movi: Vec::new(),
        idx1: None,
    };
    let mut headers = false;
    let mut part = riff;
    let mut parts = 0u64;
    loop {
        let end = clamp(&source, part.end());
        let mut at = part.data_at().saturating_add(4);
        while at.saturating_add(8) <= end {
            let Ok(h) = header(&source, at) else { break };
            at = h.next();
            if &h.id == b"idx1" && parts == 0 {
                avi.idx1 = Some(h);
            }
            if &h.id != b"LIST" {
                continue;
            }
            match &list_type(&source, &h)? {
                b"hdrl" if !headers => {
                    let body = riff::body(&source, &h, limits)?;
                    let found =
                        header::parse(body.get(4..).unwrap_or_default(), h.data_at() + 4, limits)?;
                    (avi.main, avi.streams, avi.total_frames) =
                        (found.main, found.streams, found.total_frames);
                    headers = true;
                }
                // One damaged or over the limits is left unread.
                b"INFO" if avi.info.is_empty() => {
                    let body = riff::body(&source, &h, limits).unwrap_or_default();
                    avi.info = info::texts(body.get(4..).unwrap_or_default());
                }
                b"movi" => avi.movi.push(Movi {
                    list_at: h.at,
                    data_at: h.data_at().saturating_add(4),
                    end: clamp(&source, h.end()).min(end),
                }),
                _ => {}
            }
        }
        avi.cut_short = source.size().is_some_and(|size| part.end() > size);
        parts += 1;
        limits.elements(parts, part.at)?;
        match next_part(&source, part.next()) {
            Some(next) => part = next,
            None => break,
        }
    }
    if !headers {
        return Err(Error::Invalid {
            at: 0,
            what: "an AVI file without its header list",
        });
    }
    Ok(avi)
}

/// `at`, or the source's end if that's sooner.
fn clamp<S: Source + ?Sized>(source: &S, at: u64) -> u64 {
    source.size().map_or(at, |size| at.min(size))
}

/// The OpenDML continuation (`RIFF` of type `AVIX`) at `at`, if there is one.
fn next_part<S: Source + ?Sized>(source: &S, at: u64) -> Option<Header> {
    let h = header(source, at).ok()?;
    let kind = list_type(source, &h).ok()?;
    (&h.id == b"RIFF" && &kind == b"AVIX").then_some(h)
}

#[cfg(test)]
mod testing;
#[cfg(test)]
mod tests;
