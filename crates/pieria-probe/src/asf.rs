//! Describing an ASF file (WMV, WMA): each stream's codec by its code, with what the codec's own
//! headers say where Pieria reads them, as for AVI, and the rest from the file's header. ASF
//! gives video no frame rate: it's worked out from the frames' times (`docs/observations/asf.md`).

use std::ops::ControlFlow;

use pieria_asf::{Asf, Format, Stream as AsfStream};
use pieria_avi::{BitmapInfo, VideoCodec};
use pieria_core::{Error, Limits, Source};
use pieria_headers::aac;

use crate::bit_rates;
use crate::hdr10_plus::{self, Units};
use crate::mkv::{STANDARD_RATES, bit_rate, reduce, snap};
use crate::report::{Chapter, Container, Details, Hdr, Report, SCHEMA, Stream, Video};
use crate::{Codec, video};

/// How many frames of a video stream have their times looked at for its frame rate: enough to
/// tell 24 frames a second from 24,000 in 1,001 seconds by times in whole milliseconds.
const TIMES: usize = 120;

/// How much of the file is read for the streams' first frames, where one has fewer than asked
/// for or none.
const LOOKED_AT: u64 = 32 * 1024 * 1024;

/// What's read of a stream's frames.
#[derive(Debug, Default)]
struct Start {
    /// The data of the first few.
    data: Vec<Vec<u8>>,
    /// The times of the first ones, in milliseconds.
    times: Vec<i64>,
    /// Whether one of those is MPEG-4 Part 2's bidirectional kind.
    b_frame: bool,
}

/// Describes the ASF file in `source`, within `limits`.
pub(crate) fn probe<S: Source + ?Sized>(source: &S, limits: &Limits) -> Result<Report, Error> {
    let asf = pieria_asf::read(source, limits)?;
    let codecs: Vec<Codec> = asf.streams.iter().map(codec).collect();
    let starts = starts(source, &asf, &codecs, limits)?;
    let duration_ms = asf.file.duration_ms(source.size());
    let duration_ns = duration_ms.and_then(|ms| ms.checked_mul(1_000_000));
    let shown = asf.streams.iter().zip(&codecs).zip(&starts);
    let shown = shown.filter_map(|((s, codec), start)| shown_from(s, codec, start));
    let (first, last) = (shown.clone().min(), shown.max());
    // The file lasts from its first stream's start to its last one's end, each stream lasting as
    // long as the header says the file does.
    let apart = first.zip(last).map_or(0, |(a, b)| b.abs_diff(a));
    let whole_ns = duration_ms
        .and_then(|ms| ms.checked_add(apart))
        .and_then(|ms| ms.checked_mul(1_000_000));
    let start_ns = first.map(|ms| ms.saturating_mul(1_000_000));
    let end_ns = whole_ns.and_then(|ns| ns.checked_add_signed(start_ns.unwrap_or(0)));
    let streams = asf.streams.iter().zip(codecs).zip(&starts);
    let streams = streams
        .enumerate()
        .map(|(place, ((s, codec), start))| {
            // A stream that doesn't say when it starts lasts as long as the file, by ffprobe.
            let shown = shown_from(s, &codec, start).is_some();
            let duration_ns = if shown { duration_ns } else { whole_ns };
            stream(place, s, codec, start, duration_ns)
        })
        .collect();
    Ok(Report {
        dts_hd_header: None,
        schema: SCHEMA,
        container: Container::Asf,
        duration_ns: whole_ns,
        start_ns,
        bit_rate: bit_rate(source.size(), whole_ns),
        streams,
        chapters: chapters(&asf, end_ns),
        attachments: Vec::new(),
        // Read for the whole file once its container is known.
        tags: std::collections::BTreeMap::new(),
    })
}

/// The chapters, each lasting to the next one's start, and the last to the file's end.
fn chapters(asf: &Asf, file_end_ns: Option<u64>) -> Vec<Chapter> {
    let start_ns = |c: &pieria_asf::Chapter| c.start.saturating_mul(100);
    asf.chapters
        .iter()
        .enumerate()
        .map(|(n, c)| Chapter {
            start_ns: start_ns(c),
            end_ns: asf.chapters.get(n + 1).map(start_ns).or(file_end_ns),
            title: Some(c.title.clone()).filter(|t| !t.is_empty()),
        })
        .collect()
}

/// When the stream is first shown, in milliseconds, where the file says. ASF's times are when
/// frames are decoded, and ffprobe gives none for a stream whose first frame may be shown later:
/// H.264, HEVC, VC-1's Advanced profile, and MPEG-4 Part 2 with B-frames.
fn shown_from(s: &AsfStream, codec: &Codec, start: &Start) -> Option<i64> {
    let later = match (codec, &s.format) {
        (Codec::H264 | Codec::Hevc, _) => true,
        (Codec::Vc1, Format::Video(b)) => video::vc1_advanced(b.compression) == Some(true),
        (Codec::Mpeg4Part2, _) => start.b_frame,
        _ => false,
    };
    start.times.first().copied().filter(|_| !later)
}

/// The start of each stream: its first frames' data, as many as describe it, and their times.
fn starts<S: Source + ?Sized>(
    source: &S,
    asf: &Asf,
    codecs: &[Codec],
    limits: &Limits,
) -> Result<Vec<Start>, Error> {
    // How many frames' data, and how many frames' times.
    let wanted: Vec<(usize, usize)> = asf
        .streams
        .iter()
        .zip(codecs)
        .map(|(s, codec)| match (&s.format, codec) {
            (Format::Video(_), _) => (1, TIMES),
            (Format::Audio(_), Codec::Aac) => (aac::SBR_FRAMES, 1),
            (Format::Audio(_), _) => (1, 1),
        })
        .collect();
    let mut starts: Vec<Start> = wanted.iter().map(|_| Start::default()).collect();
    let all: Vec<usize> = (0..starts.len()).collect();
    let mut began = None;
    pieria_asf::each_frame(source, asf, &all, 0, limits, |frame| {
        if let (Some(start), Some(&(data, times))) =
            (starts.get_mut(frame.stream), wanted.get(frame.stream))
        {
            if start.times.len() < times {
                start.times.push(frame.time);
                start.b_frame |= codecs.get(frame.stream) == Some(&Codec::Mpeg4Part2)
                    && pieria_avi::holds_b_frame(&frame.data);
            }
            if start.data.len() < data {
                start.data.push(frame.data);
            }
        }
        let read = frame
            .offset
            .saturating_sub(*began.get_or_insert(frame.offset));
        let done = starts
            .iter()
            .zip(&wanted)
            .all(|(s, w)| s.data.len() >= w.0 && s.times.len() >= w.1);
        Ok(if done || read > LOOKED_AT {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        })
    })?;
    Ok(starts)
}

/// A stream's codec: by its compression code for video, its format tag for audio, as ffprobe
/// names them in the files observed. Others are named by their code.
pub(crate) fn codec(s: &AsfStream) -> Codec {
    let bitmap = match &s.format {
        Format::Audio(w) => return crate::avi::wave_codec(w),
        Format::Video(b) => b,
    };
    match pieria_avi::video_codec(bitmap.compression) {
        VideoCodec::H264 => Codec::H264,
        VideoCodec::Hevc => Codec::Hevc,
        VideoCodec::Mpeg4Part2 => Codec::Mpeg4Part2,
        VideoCodec::Mpeg2 => Codec::Mpeg2Video,
        _ => match &bitmap.compression.map(|b| b.to_ascii_uppercase()) {
            b"WMV3" | b"WVC1" => Codec::Vc1,
            b"MPG1" => Codec::Mpeg1Video,
            b"VP80" => Codec::Vp8,
            b"VP90" => Codec::Vp9,
            b"AV01" => Codec::Av1,
            _ => Codec::Other(String::from_utf8_lossy(&bitmap.compression).into_owned()),
        },
    }
}

fn stream(
    place: usize,
    s: &AsfStream,
    codec: Codec,
    start: &Start,
    duration_ns: Option<u64>,
) -> Stream {
    let frames: Vec<&[u8]> = start.data.iter().map(Vec::as_slice).collect();
    let first = frames.first().copied();
    let details = match &s.format {
        Format::Video(b) => Details::Video(video_details(&codec, s, b, start)),
        Format::Audio(w) => Details::Audio(crate::avi::audio_details(&codec, w, &frames)),
    };
    let bit_rate = s
        .bit_rate
        .map(u64::from)
        .or_else(|| bit_rates::from_headers(&codec, first, &details))
        .or_else(|| bit_rates::mpeg_frame(&codec, first))
        .or(match &s.format {
            Format::Audio(w) => Some(u64::from(w.avg_bytes_per_sec) * 8).filter(|b| *b > 0),
            Format::Video(_) => None,
        });
    Stream {
        index: place,
        id: s.number.into(),
        codec,
        language: s.language.clone(),
        title: None,
        // No default flag was seen; ffprobe reports none.
        default: false,
        forced: false,
        hearing_impaired: None,
        visual_impaired: None,
        commentary: None,
        duration_ns,
        bit_rate,
        details,
    }
}

/// Whether the setup data `extra` of an H.264 stream is a configuration record, as MP4 stores
/// it, which a stream copied from MP4 keeps, its NAL units after lengths: it starts with its
/// version, 1, where a start code starts with a 0.
fn is_record(codec: &Codec, extra: &[u8]) -> bool {
    *codec == Codec::H264 && extra.first() == Some(&1)
}

fn video_details(codec: &Codec, s: &AsfStream, b: &BitmapInfo, start: &Start) -> Video {
    let frame = start.data.first().map(Vec::as_slice);
    let facts = match codec {
        _ if is_record(codec, &b.extra) => video::h264(&b.extra, frame),
        Codec::H264 | Codec::Hevc => crate::avi::parameter_set(codec, &b.extra, frame),
        Codec::Mpeg2Video => {
            video::mpeg2(&[b.extra.as_slice(), frame.unwrap_or_default()].concat())
        }
        Codec::Vc1 => video::vc1_format(b),
        Codec::Vp8 => Some(video::vp8(frame)),
        Codec::Vp9 => video::vp9(frame, None),
        Codec::Av1 => video::av1(&b.extra, frame),
        _ => None,
    }
    .unwrap_or_default();
    let pixels = |n: i32| n.checked_abs().and_then(|n| u32::try_from(n).ok());
    let aspect = s.pixel_aspect.map(|(x, y)| reduce(x.into(), y.into()));
    let aspect = aspect.and_then(|(x, y)| Some((u32::try_from(x).ok()?, u32::try_from(y).ok()?)));
    let (frame_rate, steady) = frame_rate(&start.times, facts.frame_rate).unzip();
    let units = if is_record(codec, &b.extra) {
        hdr10_plus::units(codec, &b.extra)
    } else {
        Units::StartCodes
    };
    Video {
        width: facts.width.or(pixels(b.width)).unwrap_or(0),
        height: facts.height.or(pixels(b.height)).unwrap_or(0),
        // The file's own shape goes before the codec's, as ffprobe has it.
        sample_aspect_ratio: aspect.or(facts.sample_aspect_ratio),
        rotation: None,
        mirrored: false,
        frame_rate: frame_rate.or(facts.frame_rate.map(|(n, d)| snap(n, d))),
        average_frame_rate: frame_rate.filter(|_| steady == Some(true)),
        profile: facts.profile,
        profile_name: facts.profile_name,
        level: facts.level,
        bit_depth: facts.bit_depth,
        chroma: facts.chroma,
        colour: facts.colour,
        hdr: facts.colour.and_then(|c| match c.transfer {
            16 => Some(Hdr::Pq),
            18 => Some(Hdr::Hlg),
            _ => None,
        }),
        hdr10_plus: frame.is_some_and(|f| hdr10_plus::in_frame(codec, f, units)),
        dolby_vision: None,
        interlaced: facts.interlaced,
        frames_only: facts.frames_only,
        parameter_sets_in_stream_only: facts.parameter_sets_in_stream_only,
        reorder_frames: facts.reorder_frames,
    }
}

/// The frame rate at which frames come at `times`, in milliseconds, each rounded from a multiple
/// of one duration, and whether each comes one such duration after the last. It's the rate `own`
/// the codec's headers give where that fits the times, else the standard rate that fits closest,
/// the rate of a duration in whole milliseconds, or a whole number of frames a second. None where
/// frames come at no such rate.
fn frame_rate(times: &[i64], own: Option<(u64, u64)>) -> Option<((u64, u64), bool)> {
    let steps = times.windows(2).filter_map(|w| match w {
        [a, b] => u64::try_from(b.saturating_sub(*a)).ok(),
        _ => None,
    });
    let shortest = steps.min().filter(|&ms| ms > 0)?;
    let fits = |rate: (u64, u64)| fit(times, rate).map(|(off, steady)| (rate, off, steady));
    let closest = || {
        let standard = STANDARD_RATES.into_iter().filter_map(fits);
        standard.min_by(|a, b| a.1.total_cmp(&b.1))
    };
    own.filter(|&(n, d)| n > 0 && d > 0)
        .and_then(|(n, d)| fits(snap(n, d)))
        .or_else(closest)
        .or_else(|| fits(reduce(1000, shortest)))
        .or_else(|| (1..=120).find_map(|n| fits((n, 1))))
        .map(|(rate, _, steady)| (rate, steady))
}

/// How far, in milliseconds, `times` stray from multiples of the frame duration of `rate`,
/// counted from the first, and whether they're one apart each. None where they stray by more
/// than rounding each to a millisecond can make them, where two are at the same multiple, or
/// where none are one apart.
fn fit(times: &[i64], (n, d): (u64, u64)) -> Option<(f64, bool)> {
    let first = *times.first()?;
    let duration = 1000.0 * d as f64 / n as f64;
    let (mut least, mut most) = (0.0f64, 0.0f64);
    let mut last = 0.0;
    let (mut steady, mut single) = (true, false);
    for &time in times.get(1..)? {
        let since = time.checked_sub(first)? as f64;
        let place = (since / duration).round();
        let off = since - place * duration;
        (least, most) = (least.min(off), most.max(off));
        let step = place - last;
        if step < 1.0 || most - least > 1.0 {
            return None;
        }
        steady &= step == 1.0;
        single |= step == 1.0;
        last = place;
    }
    single.then_some((most - least, steady))
}

#[cfg(test)]
mod tests;
