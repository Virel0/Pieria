//! Files that are one audio stream with no container around it: FLAC, WAV, AIFF and WavPack
//! files, and raw AC-3, E-AC-3, DTS, AAC (ADTS) and TrueHD streams.

use pieria_core::{Error, Limits, Source, Threads};
use pieria_pcm::Audio;

use crate::frames::{AHEAD, ByteStream, Frames, Tally};
use crate::sink::{Sink, Trim};
use crate::speakers;

/// A native FLAC file, its frames decoded on `threads` threads, in the order RFC 9639 gives its
/// channels.
pub(crate) fn flac<S: Source + Sync + ?Sized>(
    source: &S,
    limits: &Limits,
    threads: Threads,
    sink: &mut Sink<'_, '_>,
) -> Result<(), Error> {
    let file = pieria_flac::read(source, limits)?;
    let order = speakers::xiph(file.info.channels);
    pieria_flac::each_block_threaded(source, &file, limits, threads, false, |block| {
        sink.send(&Audio::Int(*block), &order)
    })?;
    Ok(())
}

/// A WAV, RF64, BW64, AIFF or AIFF-C file, its channels' speakers as its header gives them.
pub(crate) fn pcm<S: Source + ?Sized>(
    source: &S,
    limits: &Limits,
    sink: &mut Sink<'_, '_>,
) -> Result<(), Error> {
    let file = pieria_pcm::read(source, limits)?;
    let mut order = file.order.clone();
    order.resize(usize::from(file.channels), 0);
    pieria_pcm::each_block(source, &file, limits, |audio| sink.send(audio, &order))?;
    Ok(())
}

/// A WavPack file, its frames decoded on `threads` threads, its speakers as its channel mask
/// gives them.
pub(crate) fn wavpack<S: Source + Sync + ?Sized>(
    source: &S,
    limits: &Limits,
    threads: Threads,
    sink: &mut Sink<'_, '_>,
) -> Result<(), Error> {
    let mut layout = None;
    pieria_wavpack::each_frame_threaded(source, limits, threads, |frame| {
        let (audio, order) = crate::frames::wavpack_audio(frame, &mut layout);
        sink.send(&audio, order)
    })?;
    Ok(())
}

/// A raw AC-3, E-AC-3, DTS, ADTS or TrueHD stream, read a window at a time.
pub(crate) fn raw<S: Source + ?Sized>(
    source: &S,
    mut frames: Frames,
    start: u64,
    limits: &Limits,
    sink: &mut Sink<'_, '_>,
) -> Result<(), Error> {
    let mut stream = ByteStream::default();
    let mut tally = Tally::default();
    let mut chunk = vec![0u8; AHEAD];
    let mut at = start;
    loop {
        let got = read_at(source, at, &mut chunk)?;
        let end = got < chunk.len();
        stream.push(chunk.get(..got).unwrap_or_default(), limits)?;
        if stream.drain(&mut frames, sink, &mut tally, end)?.is_break() || end {
            break;
        }
        at = at.saturating_add(got as u64);
    }
    tally.verdict()
}

/// What a file is, by its first bytes, for those without a container Pieria's probe reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Native {
    /// A FLAC file, perhaps after an ID3v2 tag.
    Flac,
    /// WAV, RF64, BW64, AIFF or AIFF-C.
    Pcm,
    /// An AC-3 or E-AC-3 sync frame.
    Ac3,
    /// A DTS core frame (big-endian, 16-bit words), or a DTS-HD substream.
    Dts,
    /// An MP3 frame, perhaps after an ID3v2 tag.
    Mp3,
    /// An MPEG audio Layer II frame (MP2), likewise.
    Mp2,
    /// An MPEG audio Layer I frame (MP1), likewise.
    Mp1,
    /// An ADTS frame: AAC with a header on each frame.
    Aac,
    /// A WavPack block.
    WavPack,
    /// A TrueHD access unit with a major sync, as Dolby's TrueHD files start (Dolby's bitstream
    /// description, section 5.3).
    TrueHd,
}

impl Native {
    /// The kind of file in `source`, by its first bytes; for a file that starts with an ID3v2
    /// tag, as some FLAC files do, by the bytes after the tag.
    pub(crate) fn sniff<S: Source + ?Sized>(source: &S) -> Result<Option<Self>, Error> {
        let mut head = [0u8; 10];
        let got = read_at(source, 0, &mut head)?;
        let Some(&[b'I', b'D', b'3', _, _, flags, a, b, c, d]) = head.get(..got) else {
            return Ok(Self::of(head.get(..got).unwrap_or_default()));
        };
        // The tag's size, 28 bits in four bytes of seven, after its 10-byte header, and a
        // 10-byte footer where its flags say (ID3v2.4, section 3.1).
        let size = [a, b, c, d]
            .iter()
            .fold(0u64, |n, &x| (n << 7) | u64::from(x & 0x7F));
        let footer = if flags & 0x10 != 0 { 10 } else { 0 };
        let mut marker = [0u8; 4];
        let got = read_at(source, 10 + size + footer, &mut marker)?;
        let marker = marker.get(..got).unwrap_or_default();
        if marker == b"fLaC" {
            return Ok(Some(Self::Flac));
        }
        Ok(Self::mpeg(marker))
    }

    /// The kind of file `head`, its first bytes, starts.
    pub(crate) fn of(head: &[u8]) -> Option<Self> {
        match head {
            [b'f', b'L', b'a', b'C', ..] => Some(Self::Flac),
            [b'R', b'I', b'F', b'F', ..]
            | [b'R', b'F', b'6', b'4', ..]
            | [b'B', b'W', b'6', b'4', ..]
            | [b'F', b'O', b'R', b'M', ..] => Some(Self::Pcm),
            [0x0B, 0x77, ..] => Some(Self::Ac3),
            [_, _, _, _, 0xF8, 0x72, 0x6F, 0xBA, ..] => Some(Self::TrueHd),
            [b'w', b'v', b'p', b'k', ..] => Some(Self::WavPack),
            [0x7F, 0xFE, 0x80, 0x01, ..] | [0x64, 0x58, 0x20, 0x25, ..] => Some(Self::Dts),
            // ADTS's sync word and its two bits after the ID clear; MPEG audio sets them
            // (`docs/observations/aac-setup-data.md`).
            [0xFF, b, ..] if b & 0xF6 == 0xF0 => Some(Self::Aac),
            _ => Self::mpeg(head),
        }
    }

    /// MPEG audio of the layer the frame header `head` starts with gives.
    fn mpeg(head: &[u8]) -> Option<Self> {
        match pieria_mp3::Header::parse(head).ok()?.layer {
            1 => Some(Self::Mp1),
            2 => Some(Self::Mp2),
            _ => Some(Self::Mp3),
        }
    }

    /// Decodes the file's one stream.
    /// Where the stream's frames start and how to trim them: for MP3, past an ID3v2 tag and a
    /// Xing or Info frame, trimmed as that frame says.
    pub(crate) fn start<S: Source + ?Sized>(self, source: &S) -> Result<(u64, Trim), Error> {
        if self != Self::Mp3 {
            return Ok((0, Trim::default()));
        }
        let mut head = [0u8; 10];
        let got = read_at(source, 0, &mut head)?;
        let mut at = 0;
        if let Some(&[b'I', b'D', b'3', _, _, flags, a, b, c, d]) = head.get(..got) {
            let size = [a, b, c, d]
                .iter()
                .fold(0u64, |n, &x| (n << 7) | u64::from(x & 0x7F));
            at = 10 + size + if flags & 0x10 != 0 { 10 } else { 0 };
        }
        let mut frame = vec![0u8; 2881];
        let got = read_at(source, at, &mut frame)?;
        let frame = frame.get(..got).unwrap_or_default();
        let Ok(header) = pieria_mp3::Header::parse(frame) else {
            return Ok((at, Trim::default()));
        };
        let length = header.frame_length();
        let Some(info) = frame.get(..length).and_then(pieria_mp3::Info::parse) else {
            return Ok((at, Trim::default()));
        };
        // The Info frame holds no audio; its frame count, or the file's length, gives the
        // stream's.
        let frames = source
            .size()
            .map_or(0, |len| len.saturating_sub(at) / length as u64);
        let trim = info.trim(frames, header.samples() as u64).map_or_else(
            Trim::default,
            |(skip, keep)| Trim {
                skip,
                keep: Some(keep),
            },
        );
        Ok((at + length as u64, trim))
    }

    pub(crate) fn decode<S: Source + Sync + ?Sized>(
        self,
        source: &S,
        start: u64,
        limits: &Limits,
        threads: Threads,
        sink: &mut Sink<'_, '_>,
    ) -> Result<(), Error> {
        match self {
            Self::Flac => flac(source, limits, threads, sink),
            Self::Pcm => pcm(source, limits, sink),
            Self::Ac3 => raw(source, Frames::ac3(), start, limits, sink),
            Self::Dts => raw(source, Frames::dts(), start, limits, sink),
            Self::Mp3 | Self::Mp2 | Self::Mp1 => raw(source, Frames::mp3(), start, limits, sink),
            Self::Aac => raw(source, Frames::adts(), start, limits, sink),
            Self::WavPack => wavpack(source, limits, threads, sink),
            Self::TrueHd => raw(source, Frames::truehd(), start, limits, sink),
        }
    }
}

/// Reads up to `buf.len()` bytes at `at`, as many as the source holds there.
fn read_at<S: Source + ?Sized>(source: &S, at: u64, buf: &mut [u8]) -> Result<usize, Error> {
    let mut got = 0;
    while let Some(rest) = buf.get_mut(got..).filter(|r| !r.is_empty()) {
        let offset = at.saturating_add(got as u64);
        match source.read_at(offset, rest) {
            Ok(0) => break,
            Ok(n) => got += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => {
                return Err(Error::Read {
                    at: offset,
                    kind: e.kind(),
                });
            }
        }
    }
    Ok(got)
}

#[cfg(test)]
mod tests;
