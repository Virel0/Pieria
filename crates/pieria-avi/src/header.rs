//! The header list (`hdrl`): the main header (`avih`), a stream list (`strl`) per stream with
//! its header (`strh`), format (`strf`), name (`strn`), OpenDML index (`indx`) and video
//! properties (`vprp`), and OpenDML's extended header (`odml`, `dmlh`), as Microsoft's AVI
//! RIFF File Reference and the OpenDML AVI File Format Extensions 1.02 describe them.

use pieria_core::{Error, Limits};

use crate::fields::Fields;
use crate::format::{BitmapInfo, WaveFormat, bitmap_info, wave_format};
use crate::opendml::{Indx, parse_indx};
use crate::riff::{FourCc, chunks};

/// Streams are numbered in their data chunks' codes by two decimal digits.
pub(crate) const MAX_STREAMS: usize = 100;

/// The main AVI header (`AVIMAINHEADER`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MainHeader {
    /// `dwMicroSecPerFrame`.
    pub micro_sec_per_frame: u32,
    /// `dwMaxBytesPerSec`.
    pub max_bytes_per_sec: u32,
    /// `dwFlags`.
    pub flags: u32,
    /// `dwTotalFrames`: the frames in the first RIFF list, by OpenDML.
    pub total_frames: u32,
    /// `dwInitialFrames`.
    pub initial_frames: u32,
    /// `dwStreams`, as the header says; [`crate::Avi::streams`] holds those found.
    pub streams: u32,
    /// `dwSuggestedBufferSize`.
    pub suggested_buffer_size: u32,
    /// `dwWidth`.
    pub width: u32,
    /// `dwHeight`.
    pub height: u32,
}

/// What a stream carries, by its header's `fccType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamKind {
    /// `vids`.
    Video,
    /// `auds`.
    Audio,
    /// `txts`.
    Text,
    /// `mids`.
    Midi,
    /// Any other type.
    Other(FourCc),
}

/// A stream's format chunk, read by its kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Format {
    /// A video stream's `BITMAPINFOHEADER`.
    Video(BitmapInfo),
    /// An audio stream's `WAVEFORMATEX`.
    Audio(WaveFormat),
    /// Any other stream's format, as stored.
    Other(Vec<u8>),
}

/// OpenDML's video properties header (`vprp`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoProperties {
    /// `VideoFormatToken`.
    pub format_token: u32,
    /// `VideoStandard`: 1 PAL, 2 NTSC, 3 SECAM, 0 unknown.
    pub video_standard: u32,
    /// `dwVerticalRefreshRate`.
    pub vertical_refresh_rate: u32,
    /// `dwFrameAspectRatio`, as across and down: its high word, then its low word.
    pub frame_aspect_ratio: (u16, u16),
    /// `dwFrameWidthInPixels`.
    pub frame_width: u32,
    /// `dwFrameHeightInLines`.
    pub frame_height: u32,
    /// `nbFieldPerFrame`: 1 progressive, 2 interlaced.
    pub fields_per_frame: u32,
}

/// One stream, as its stream list describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stream {
    /// `fccType`.
    pub kind: StreamKind,
    /// `fccHandler`, the codec's preferred handler.
    pub handler: FourCc,
    /// `dwFlags`.
    pub flags: u32,
    /// `wPriority`.
    pub priority: u16,
    /// `wLanguage`.
    pub language: u16,
    /// `dwInitialFrames`.
    pub initial_frames: u32,
    /// `dwScale`: with [`Stream::rate`], the stream's tick is `scale / rate` seconds.
    pub scale: u32,
    /// `dwRate`.
    pub rate: u32,
    /// `dwStart`, in ticks.
    pub start: u32,
    /// `dwLength`, in ticks.
    pub length: u32,
    /// `dwSuggestedBufferSize`.
    pub suggested_buffer_size: u32,
    /// `dwQuality`.
    pub quality: u32,
    /// `dwSampleSize`: 0 when each chunk is one sample (a video frame, an audio frame of a
    /// codec such as MP3), else the bytes of one sample, many of which a chunk may hold.
    pub sample_size: u32,
    /// `rcFrame`: left, top, right, bottom.
    pub frame: [i16; 4],
    /// The format chunk.
    pub format: Format,
    /// The stream's name (`strn`), if it has one.
    pub name: Option<String>,
    /// OpenDML's video properties, if the stream has them.
    pub properties: Option<VideoProperties>,
    /// OpenDML's index of the stream (`indx`), if it has one.
    pub(crate) indx: Option<Indx>,
}

/// What the header list holds.
#[derive(Debug, Default)]
pub(crate) struct Headers {
    pub main: MainHeader,
    pub streams: Vec<Stream>,
    pub total_frames: Option<u32>,
}

/// Reads the header list's data after its type, `bytes`, which start at byte `at`.
pub(crate) fn parse(bytes: &[u8], at: u64, limits: &Limits) -> Result<Headers, Error> {
    let mut h = Headers::default();
    let mut main = false;
    for chunk in chunks(bytes, at) {
        let (header, data) = chunk?;
        match (&header.id, list_kind(data)) {
            (b"avih", _) => {
                h.main = main_header(data, header.data_at())?;
                main = true;
            }
            (b"LIST", Some((b"strl", rest))) => {
                if h.streams.len() >= MAX_STREAMS {
                    return Err(Error::Unsupported {
                        at: header.at,
                        what: "more than 100 streams",
                    });
                }
                h.streams
                    .push(stream(rest, header.data_at().saturating_add(4), limits)?);
            }
            (b"LIST", Some((b"odml", rest))) => {
                for c in chunks(rest, header.data_at().saturating_add(4)) {
                    let (dmlh, data) = c?;
                    if &dmlh.id == b"dmlh" {
                        h.total_frames = Fields::new(data, dmlh.data_at()).u32().ok();
                    }
                }
            }
            _ => {}
        }
    }
    if !main {
        return Err(Error::Invalid {
            at,
            what: "a header list without its main header",
        });
    }
    Ok(h)
}

/// A list's type and the data after it, if `data` is a list's.
fn list_kind(data: &[u8]) -> Option<(&[u8; 4], &[u8])> {
    let (kind, rest) = data.split_first_chunk::<4>()?;
    Some((kind, rest))
}

fn main_header(data: &[u8], at: u64) -> Result<MainHeader, Error> {
    let mut f = Fields::new(data, at);
    Ok(MainHeader {
        micro_sec_per_frame: f.u32()?,
        max_bytes_per_sec: f.u32()?,
        flags: {
            let _padding_granularity = f.u32()?;
            f.u32()?
        },
        total_frames: f.u32()?,
        initial_frames: f.u32()?,
        streams: f.u32()?,
        suggested_buffer_size: f.u32()?,
        width: f.u32()?,
        height: f.u32()?,
    })
}

/// Reads a stream list's data after its type: its header, then its format, which the header's
/// type says how to read, then whatever else it holds.
fn stream(bytes: &[u8], at: u64, limits: &Limits) -> Result<Stream, Error> {
    let mut list = chunks(bytes, at);
    let missing = Error::Invalid {
        at,
        what: "a stream list without its header and format",
    };
    let (strh, data) = list.next().ok_or(missing.clone())??;
    if &strh.id != b"strh" {
        return Err(missing);
    }
    let mut s = stream_header(data, strh.data_at())?;
    for chunk in list {
        let (header, data) = chunk?;
        match &header.id {
            b"strf" => {
                s.format = match s.kind {
                    StreamKind::Video => Format::Video(bitmap_info(data, header.data_at())?),
                    StreamKind::Audio => Format::Audio(wave_format(data, header.data_at())?),
                    _ => Format::Other(data.to_vec()),
                };
            }
            b"strn" => {
                let text = data.split(|&b| b == 0).next().unwrap_or_default();
                s.name = Some(String::from_utf8_lossy(text).into_owned());
            }
            b"indx" => s.indx = Some(parse_indx(data, header.data_at(), limits)?),
            b"vprp" => s.properties = Some(properties(data, header.data_at())?),
            _ => {}
        }
    }
    Ok(s)
}

fn stream_header(data: &[u8], at: u64) -> Result<Stream, Error> {
    let mut f = Fields::new(data, at);
    let kind = match &f.array()? {
        b"vids" => StreamKind::Video,
        b"auds" => StreamKind::Audio,
        b"txts" => StreamKind::Text,
        b"mids" => StreamKind::Midi,
        other => StreamKind::Other(*other),
    };
    let mut s = Stream {
        kind,
        handler: f.array()?,
        flags: f.u32()?,
        priority: f.u16()?,
        language: f.u16()?,
        initial_frames: f.u32()?,
        scale: f.u32()?,
        rate: f.u32()?,
        start: f.u32()?,
        length: f.u32()?,
        suggested_buffer_size: f.u32()?,
        quality: f.u32()?,
        sample_size: f.u32()?,
        frame: [0; 4],
        format: Format::Other(Vec::new()),
        name: None,
        properties: None,
        indx: None,
    };
    // Older writers stop before the frame rectangle.
    if let (Ok(l), Ok(t), Ok(r), Ok(b)) = (f.i16(), f.i16(), f.i16(), f.i16()) {
        s.frame = [l, t, r, b];
    }
    Ok(s)
}

fn properties(data: &[u8], at: u64) -> Result<VideoProperties, Error> {
    let mut f = Fields::new(data, at);
    let format_token = f.u32()?;
    let video_standard = f.u32()?;
    let vertical_refresh_rate = f.u32()?;
    let _h_total = f.u32()?;
    let _v_total = f.u32()?;
    let ratio = f.u32()?;
    Ok(VideoProperties {
        format_token,
        video_standard,
        vertical_refresh_rate,
        frame_aspect_ratio: ((ratio >> 16) as u16, (ratio & 0xFFFF) as u16),
        frame_width: f.u32()?,
        frame_height: f.u32()?,
        fields_per_frame: f.u32()?,
    })
}

#[cfg(test)]
mod tests;
