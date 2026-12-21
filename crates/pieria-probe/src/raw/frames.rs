//! Raw streams of frames: MPEG audio, ADTS, AC-3 and E-AC-3, DTS and TrueHD, each described from
//! its first frames. MPEG audio lasts as its Xing or Info frame says, or as long as its frames
//! add up to, as do ADTS and E-AC-3 streams, whose frames vary in size; AC-3 lasts as its
//! nominal bit rate says, and a DTS core as many of its first frame as the file holds, as its
//! encoders write frames of one size; TrueHD's length isn't told, as ffprobe tells none.

use pieria_core::{Error, Source};
use pieria_headers::{aac, ac3, dts};

use super::{Described, duration_ns, id3_end, read_up_to};
use crate::Codec;
use crate::audio::{self, Setup};
use crate::report::Container;

/// The most bytes read from a stream's start to describe it: enough for several frames of
/// every codec here.
pub(super) const START: usize = 64 * 1024;

/// The bytes of a sync frame read to know its size and samples: more than the longest header
/// the reader takes, E-AC-3's with its mixing metadata.
const DOLBY_HEADER: usize = 512;

/// An MPEG audio file, past any ID3v2 tag: its first frame's header gives the details; a Xing
/// or Info frame first gives the frame count, and where it names the encoder's delay and
/// padding, the samples kept between them, as `pieria_mp3::Info` reads them. Without a frame
/// count the frames are counted. The file starts at 0, where the first sample kept is, as
/// `pieria-audio` decodes it; ffprobe gives the samples dropped as its start time.
pub(super) fn mpeg<S: Source + ?Sized>(source: &S) -> Result<Described, Error> {
    let mut head = [0u8; 10];
    let got = read_up_to(source, 0, &mut head)?;
    let at = id3_end(head.get(..got).unwrap_or_default()).unwrap_or(0);
    let mut frame = vec![0u8; 2881];
    let got = read_up_to(source, at, &mut frame)?;
    let frame = frame.get(..got).unwrap_or_default();
    let first = pieria_mp3::Header::parse(frame)?;
    let codec = match first.layer {
        1 => Codec::Mp1,
        2 => Codec::Mp2,
        _ => Codec::Mp3,
    };
    let details = audio::audio(&codec, Setup::None, &[frame], audio::Container::default());
    let (rate, samples) = (first.sample_rate(), first.samples() as u64);
    let length = first.frame_length();
    let info = frame.get(..length).and_then(pieria_mp3::Info::parse);
    let frames = match info.and_then(|i| i.frames) {
        Some(n) => u64::from(n),
        None => {
            let from = at + if info.is_some() { length as u64 } else { 0 };
            mpeg_frames(source, from, &first)?
        }
    };
    let kept = info
        .and_then(|i| i.trim(frames, samples))
        .map_or(frames.saturating_mul(samples), |(_, keep)| keep);
    Ok(Described {
        container: Container::Mp3,
        codec,
        audio: details,
        duration_ns: duration_ns(kept, rate),
        start_ns: Some(0),
    })
}

/// The frames from `at` on of the layer and rate of `first`.
fn mpeg_frames<S: Source + ?Sized>(
    source: &S,
    at: u64,
    first: &pieria_mp3::Header,
) -> Result<u64, Error> {
    count(source, at, 4, 0xFF, |h| {
        let g = pieria_mp3::Header::parse(h).ok()?;
        let like = (g.layer, g.sample_rate()) == (first.layer, first.sample_rate());
        (like && g.frame_length() > 0).then_some((g.frame_length(), 1))
    })
}

/// An ADTS stream: its first frames give the details, as in a transport stream, and its frames,
/// 1024 samples at the core's rate for each raw data block a frame's header counts, are
/// counted.
pub(super) fn adts<S: Source + ?Sized>(source: &S) -> Result<Described, Error> {
    let start = read_start(source)?;
    let first = aac::parse_adts(&start)?;
    let mut frames = Vec::new();
    let mut rest = start.as_slice();
    while let Ok(h) = aac::parse_adts(rest) {
        let Some((frame, after)) = rest.split_at_checked(h.frame_length) else {
            break;
        };
        frames.push(frame);
        rest = after;
    }
    let details = audio::audio(
        &Codec::Aac,
        Setup::None,
        &frames,
        audio::Container::default(),
    );
    let samples = count(source, 0, 7, 0xFF, |h| {
        let g = aac::parse_adts(h).ok()?;
        let samples = u64::from(g.raw_blocks) * 1024;
        (g.sample_rate == first.sample_rate).then_some((g.frame_length, samples))
    })?;
    Ok(Described {
        container: Container::Adts,
        codec: Codec::Aac,
        audio: details,
        duration_ns: duration_ns(samples, first.sample_rate),
        start_ns: Some(0),
    })
}

/// An AC-3 or E-AC-3 stream: E-AC-3 where its first program has an E-AC-3 frame, as a Blu-ray
/// stream's AC-3 frame followed by E-AC-3 dependents has. The program its first frame starts
/// gives the details. AC-3 lasts as long as its bytes take at the nominal bit rate its first
/// frame names, which every frame of a stream shares (at 44.1 kHz frames of a rate differ by
/// a word, and the rate gives their average); E-AC-3's frames, which have no nominal rate, are
/// counted.
pub(super) fn dolby<S: Source + ?Sized>(source: &S) -> Result<Described, Error> {
    let start = read_start(source)?;
    let (first, enhanced) = first_program(&start)?;
    let codec = if enhanced { Codec::Eac3 } else { Codec::Ac3 };
    let details = audio::audio(&codec, Setup::None, &[&start], audio::Container::default());
    let duration_ns = match first {
        // Its bits over the bit rate: the bit rate counts as the duration's "sample rate".
        ac3::SyncFrame::Ac3(f) if !enhanced => source
            .size()
            .and_then(|bytes| duration_ns(bytes.saturating_mul(8), f.bit_rate.checked_mul(1000)?)),
        ac3::SyncFrame::Ac3(f) => duration_ns(dolby_samples(source, f.sample_rate)?, f.sample_rate),
        ac3::SyncFrame::Eac3(f) => {
            duration_ns(dolby_samples(source, f.sample_rate)?, f.sample_rate)
        }
    };
    Ok(Described {
        container: if enhanced {
            Container::Eac3
        } else {
            Container::Ac3
        },
        codec,
        audio: details,
        duration_ns,
        start_ns: Some(0),
    })
}

/// The samples of the AC-3 and E-AC-3 frames at `rate` from the start of `source` on: those of
/// independent substream 0, whose frames every program has (ETSI TS 102 366, E.1.3.1.2), an
/// AC-3 frame counting as one. Dependent substreams carry more channels of the same samples,
/// and other independent substreams other programs of the same time.
fn dolby_samples<S: Source + ?Sized>(source: &S, rate: u32) -> Result<u64, Error> {
    count(source, 0, DOLBY_HEADER, 0x0B, |h| {
        let (size, samples, frame_rate) = match ac3::parse_syncframe(h).ok()? {
            ac3::SyncFrame::Ac3(f) => (f.size, 1536, f.sample_rate),
            ac3::SyncFrame::Eac3(f) if f.stream_type == 1 || f.substream_id != 0 => {
                (f.size, 0, rate)
            }
            ac3::SyncFrame::Eac3(f) => (f.size, u64::from(f.blocks) * 256, f.sample_rate),
        };
        (frame_rate == rate).then_some((size, samples))
    })
}

/// The first frame of `data`, and whether the program it starts has an E-AC-3 frame: a program
/// is an independent frame and the dependent frames after it.
fn first_program(data: &[u8]) -> Result<(ac3::SyncFrame, bool), Error> {
    let first = ac3::parse_syncframe(data)?;
    let mut enhanced = matches!(first, ac3::SyncFrame::Eac3(_));
    let mut size = first.size();
    while let Some(rest) = data.get(size..).filter(|r| !r.is_empty()) {
        match ac3::parse_syncframe(rest) {
            Ok(ac3::SyncFrame::Eac3(f)) if f.stream_type == 1 => {
                size = size.saturating_add(f.size);
                enhanced = true;
            }
            _ => break,
        }
    }
    Ok((first, enhanced))
}

/// A DTS stream: its first frame gives the details, and where it starts with a core and has no
/// extension substream, whose size varies, its size the length.
pub(super) fn dts<S: Source + ?Sized>(source: &S) -> Result<Described, Error> {
    let start = read_start(source)?;
    let frame = dts::describe(&start)?;
    let details = audio::audio(
        &Codec::Dts,
        Setup::None,
        &[&start],
        audio::Container::default(),
    );
    let duration_ns = match (frame.core, &frame.substream) {
        (Some(core), None) => {
            of_first(source, core.size, u64::from(core.samples), core.sample_rate)
        }
        _ => None,
    };
    Ok(Described {
        container: Container::Dts,
        codec: Codec::Dts,
        audio: details,
        duration_ns,
        start_ns: Some(0),
    })
}

/// A TrueHD stream: its first major sync tells whether it carries Atmos, and its first access
/// unit, decoded as `pieria-audio` decodes it, the rate, depth, channels and speakers of the
/// presentation it gives; where that unit doesn't decode, they aren't told.
pub(super) fn truehd<S: Source + ?Sized>(source: &S) -> Result<Described, Error> {
    let start = read_start(source)?;
    let mut details = audio::audio(
        &Codec::TrueHd,
        Setup::None,
        &[&start],
        audio::Container::default(),
    );
    let mut decoder = pieria_truehd::Decoder::new();
    if let Ok((frame, _)) = decoder.decode(&start) {
        details.sample_rate = Some(frame.block.sample_rate);
        details.channels = Some(u32::from(frame.block.channels));
        details.bit_depth = Some(frame.block.bits_per_sample);
        details.speakers = Some(
            frame
                .speakers
                .iter()
                .fold(0, |m, &s| m | crate::speakers::from_truehd(s)),
        );
    }
    Ok(Described {
        container: Container::TrueHd,
        codec: Codec::TrueHd,
        audio: details,
        duration_ns: None,
        start_ns: Some(0),
    })
}

/// The first [`START`] bytes of `source`, or all of it if it's shorter.
pub(super) fn read_start<S: Source + ?Sized>(source: &S) -> Result<Vec<u8>, Error> {
    let mut start = vec![0u8; START];
    let got = read_up_to(source, 0, &mut start)?;
    start.truncate(got);
    Ok(start)
}

/// How long a stream of frames like its first lasts: as many whole frames of `size` bytes, of
/// `samples` samples at `rate`, as the source holds.
fn of_first<S: Source + ?Sized>(source: &S, size: usize, samples: u64, rate: u32) -> Option<u64> {
    let frames = source.size()? / u64::try_from(size).ok().filter(|&s| s > 0)?;
    duration_ns(frames.saturating_mul(samples), rate)
}

/// How many bytes [`count`] reads at once.
const WINDOW: usize = 64 * 1024;

/// The samples of the frames from `at` to the end of `source`: `frame` reads a header of up
/// to `header` bytes (at most [`WINDOW`]) and gives its frame's size and samples, or `None`
/// where none starts. Where no frame starts, the count goes on at the next `sync` byte, the
/// first of every header here, as past damage, looked for in the bytes already read; a frame
/// cut short by the end of the file isn't counted. Each byte is read once, and a header's
/// bytes again where it crosses the end of a window.
fn count<S: Source + ?Sized>(
    source: &S,
    mut at: u64,
    header: usize,
    sync: u8,
    frame: impl Fn(&[u8]) -> Option<(usize, u64)>,
) -> Result<u64, Error> {
    let end = source.size().ok_or(Error::Unsupported {
        at: 0,
        what: "a raw stream of unknown length",
    })?;
    let mut window = vec![0u8; WINDOW];
    // The window holds the bytes from `start`, `held` of them.
    let (mut start, mut held) = (at, 0usize);
    let mut samples = 0u64;
    while at < end {
        let wanted = header.min(usize::try_from(end - at).unwrap_or(usize::MAX));
        let off = usize::try_from(at - start).unwrap_or(usize::MAX);
        if off.saturating_add(wanted) > held {
            start = at;
            held = read_up_to(source, at, &mut window)?;
            if held == 0 {
                break;
            }
        }
        let off = usize::try_from(at - start).unwrap_or(usize::MAX);
        let head = window.get(off..held.min(off.saturating_add(header)));
        match head.and_then(&frame).filter(|&(size, _)| size > 0) {
            Some((size, n)) if at.saturating_add(size as u64) <= end => {
                samples = samples.saturating_add(n);
                at = at.saturating_add(size as u64);
            }
            Some(_) => break,
            None => {
                let rest = window.get(off + 1..held).unwrap_or_default();
                let next = rest.iter().position(|&b| b == sync).unwrap_or(rest.len());
                at = at.saturating_add(1 + next as u64);
            }
        }
    }
    Ok(samples)
}
