//! Files that are one audio stream with no container around it: FLAC, WAV, AIFF, WavPack,
//! Monkey's Audio and Musepack files, and raw AC-3, E-AC-3, DTS, AAC (ADTS) and TrueHD streams.

use pieria_core::{Error, Limits, Source, Threads};
use pieria_pcm::Audio;
use pieria_probe::RawFile;

use crate::frames::{AHEAD, ByteStream, Frames, Tally};
use crate::sink::{Placed, Sink, Trim};
use crate::speakers;
use crate::window::Seek;

mod carrier;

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
/// gives them; a hybrid file with its correction file where the source has one beside it.
pub(crate) fn wavpack<S: Source + Sync + ?Sized>(
    source: &S,
    limits: &Limits,
    threads: Threads,
    sink: &mut Sink<'_, '_>,
) -> Result<(), Error> {
    let mut layout = None;
    let correction = source.companion();
    pieria_wavpack::each_frame_threaded_corrected(source, correction, limits, threads, |frame| {
        let (audio, order) = crate::frames::wavpack_audio(frame, &mut layout);
        sink.send(&audio, order)
    })?;
    Ok(())
}

/// A Monkey's Audio file, its frames decoded on `threads` threads, its speakers as the WAV
/// header it keeps gives them; from the sample `seek` asks for.
pub(crate) fn ape<S: Source + Sync + ?Sized>(
    source: &S,
    limits: &Limits,
    threads: Threads,
    seek: &Seek<'_>,
    sink: &mut Sink<'_, '_>,
) -> Result<(), Error> {
    let file = pieria_ape::read(source, limits)?;
    let order = speakers::wavpack(file.info.mask, file.info.channels);
    let from = seek.first_sample(file.info.sample_rate);
    sink.place(Placed {
        at: from as f64,
        within: 0.0,
        frames_from: None,
    });
    pieria_ape::each_block(
        source,
        &file,
        limits,
        threads,
        from,
        |samples| match samples {
            pieria_ape::Samples::Int(b) => sink.send(&Audio::Int(*b), &order),
            pieria_ape::Samples::Float(b) => sink.send(&Audio::Float(*b), &order),
        },
    )?;
    Ok(())
}

/// A Musepack file, from the sample `seek` asks for.
pub(crate) fn musepack<S: Source + ?Sized>(
    source: &S,
    limits: &Limits,
    seek: &Seek<'_>,
    sink: &mut Sink<'_, '_>,
) -> Result<(), Error> {
    let file = pieria_mpc::read(source, limits)?;
    let order = speakers::wavpack(0, file.info.channels);
    let from = seek.first_sample(file.info.sample_rate);
    sink.place(Placed {
        at: from as f64,
        within: 0.0,
        frames_from: None,
    });
    pieria_mpc::each_block(source, &file, limits, from, |block| {
        sink.send(&Audio::Float(*block), &order)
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
    /// A DTS-HD STRMDATA payload with declared sample boundaries.
    Carrier(carrier::Carrier),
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
    /// A Monkey's Audio file, perhaps after an ID3v2 tag.
    Ape,
    /// A Musepack file, likewise.
    Musepack,
    /// A TrueHD access unit with a major sync, as Dolby's TrueHD files start (Dolby's bitstream
    /// description, section 5.3).
    TrueHd,
}

impl Native {
    /// The kind of file in `source`, by its first bytes; for a file that starts with an ID3v2
    /// tag, as some FLAC files do, by the bytes after the tag, as `pieria_probe` tells it.
    /// A Blu-ray transport stream starts with a timestamp, which can start like a raw frame:
    /// such a file is taken as raw only where `pieria_probe` doesn't read it as a transport
    /// stream.
    pub(crate) fn sniff<S: Source + ?Sized>(
        source: &S,
        limits: &Limits,
    ) -> Result<Option<Self>, Error> {
        let Some(raw) = RawFile::sniff(source)? else {
            return Ok(carrier::Carrier::dtshd(source, limits)?.map(Self::Carrier));
        };
        let mut sync = [0u8; 1];
        if read_at(source, 4, &mut sync)? == 1
            && sync == [0x47]
            && pieria_probe::probe(source, limits)
                .is_ok_and(|report| report.container == pieria_probe::Container::MpegTs)
        {
            return Ok(None);
        }
        Ok(Some(Self::from(raw)))
    }

    /// The kind of file `head`, its first bytes, starts.
    #[cfg(test)]
    pub(crate) fn of(head: &[u8]) -> Option<Self> {
        RawFile::of(head).map(Self::from)
    }

    /// Decodes the file's one stream.
    /// Where the stream's frames start and how to trim them: for MP3, past an ID3v2 tag and a
    /// Xing or Info frame, trimmed as that frame says.
    pub(crate) fn start<S: Source + ?Sized>(self, source: &S) -> Result<(u64, Trim), Error> {
        if let Self::Carrier(c) = self {
            return Ok((0, c.trim));
        }
        if self != Self::Mp3 {
            return Ok((0, Trim::default()));
        }
        let mut head = [0u8; 10];
        let got = read_at(source, 0, &mut head)?;
        let at = pieria_probe::id3_end(head.get(..got).unwrap_or_default()).unwrap_or(0);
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
        seek: &Seek<'_>,
        sink: &mut Sink<'_, '_>,
    ) -> Result<(), Error> {
        match self {
            Self::Flac => flac(source, limits, threads, sink),
            Self::Pcm => pcm(source, limits, sink),
            Self::Ac3 => raw(source, Frames::ac3(), start, limits, sink),
            Self::Dts => raw(source, Frames::dts(), start, limits, sink),
            Self::Carrier(c) => c.decode(source, limits, sink),
            Self::Mp3 | Self::Mp2 | Self::Mp1 => raw(source, Frames::mp3(), start, limits, sink),
            Self::Aac => raw(source, Frames::adts(), start, limits, sink),
            Self::WavPack => wavpack(source, limits, threads, sink),
            Self::Ape => ape(source, limits, threads, seek, sink),
            Self::Musepack => musepack(source, limits, seek, sink),
            Self::TrueHd => raw(source, Frames::truehd(), start, limits, sink),
        }
    }
}

impl From<RawFile> for Native {
    fn from(raw: RawFile) -> Self {
        match raw {
            RawFile::Flac => Self::Flac,
            RawFile::Pcm => Self::Pcm,
            RawFile::Ac3 => Self::Ac3,
            RawFile::Dts => Self::Dts,
            RawFile::Mp3 => Self::Mp3,
            RawFile::Mp2 => Self::Mp2,
            RawFile::Mp1 => Self::Mp1,
            RawFile::Adts => Self::Aac,
            RawFile::WavPack => Self::WavPack,
            RawFile::Ape => Self::Ape,
            RawFile::Musepack => Self::Musepack,
            RawFile::TrueHd => Self::TrueHd,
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
