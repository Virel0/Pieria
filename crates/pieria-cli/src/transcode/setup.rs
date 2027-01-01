//! What a `pieria transcode` run is set up with, from its options and the file: the bit depth
//! and size to encode at, the subtitles, where the audio starts, the colour the container
//! describes, the frame rate the encoder is told, and the segments.

use std::ffi::OsString;
use std::ops::ControlFlow;
use std::thread::{Scope, ScopedJoinHandle};

use pieria_core::Limits;
use pieria_headers::vp9;
use pieria_probe::{Details, Report};
use pieria_remux::{File, Start, Tracks};
use pieria_scale::Turn;

use pieria_gpu::decode::Codec;

use super::audio::{self, Become, Copying, Queue, Run};
use super::encoders::{Choice, MOST_PICTURES, VideoCodec};
use super::options::{Format, Options};
use super::unsupported;
use crate::cut::Cut;
use crate::gpu_decode::burn::{self, Script};
use crate::gpu_decode::process::Container;
use crate::{Failure, failure};

mod decoding;
mod described;
#[cfg(feature = "dolby-vision-5")]
pub(crate) mod profile_5;

#[cfg(test)]
pub(crate) use decoding::{decoding, no_gpu_decodes, processed_on, undecoded, vp9_api};
pub(crate) use decoding::{decoding_anywhere, node_beside, place, with_host};
pub(crate) use described::{Described, said};

/// The most packets [`source_depth`] reads for a VP9 frame header, as `pieria-probe` looks at
/// a track's first 16 samples for its timing: a file whose first packets don't read, or flag
/// no keyframe, isn't read to its end before decoding starts.
const DEPTH_PACKETS: usize = 16;

/// The source's bit depth: as the probe gives it, but 8 for MPEG-2, MPEG-4 Part 2 and VP8, and for VP9 as the
/// container itself says (Matroska's `BitsPerChannel`, which it seldom gives), else as the colour configuration of
/// the first frame from `start` that reads does (VP9 Bitstream & Decoding Process Specification
/// v0.7, 6.2.2), looking no further than the first keyframe or [`DEPTH_PACKETS`] packets; none
/// where neither says. The probe's VP9 depth, from the file's first frame alone, isn't taken:
/// a file whose first frame doesn't read would be taken as 8 bits.
pub(crate) fn source_depth(
    (source, file): (super::Media<'_>, &File<'_>),
    (tracks, start): (&Tracks, Option<Start>),
    (codec, details): (Codec, &pieria_probe::Video),
) -> Result<Option<u8>, Failure> {
    match codec {
        Codec::Vp9 => {}
        // These have no other here, and the probe says none.
        Codec::Mpeg2 | Codec::Mpeg4 | Codec::Vp8 => return Ok(Some(8)),
        _ => return Ok(details.bit_depth),
    }
    if let Some(bits) = Container::of(file, tracks.video).bit_depth {
        return Ok(Some(bits));
    }
    let limits = Limits::default();
    let mut scan = DepthScan::default();
    pieria_remux::each_packet(source, file, tracks, start, &limits, |packet| {
        Ok(scan.take(&packet.data, packet.keyframe))
    })
    .map_err(failure)?;
    Ok(scan.depth)
}

/// [`source_depth`]'s reading of VP9 packets, in order.
#[derive(Default)]
pub(crate) struct DepthScan {
    headers: vp9::Stream,
    read: usize,
    /// The bit depth of the first frame that read.
    pub(crate) depth: Option<u8>,
}

impl DepthScan {
    /// Takes the next packet, `keyframe` if flagged so: whether to read another.
    pub(crate) fn take(&mut self, data: &[u8], keyframe: bool) -> ControlFlow<()> {
        self.read += 1;
        for frame in vp9::frames(data).unwrap_or_default() {
            if let Ok(Some(vp9::Frame::Decode { header, .. })) = self.headers.frame(frame) {
                self.depth = Some(header.color.bit_depth);
                return ControlFlow::Break(());
            }
        }
        if keyframe || self.read >= DEPTH_PACKETS {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    }
}

/// The bit depth to encode at: `--depth`, or 8 for H.264 and tone-mapped pictures, else the
/// source's.
pub(crate) fn target_depth(o: &Options, source: u8) -> u8 {
    match (o.depth, o.encoder.codec) {
        (Some(d), _) => d,
        (None, VideoCodec::H264) => 8,
        (None, VideoCodec::H265 | VideoCodec::Av1) if o.processing.tonemap.is_some() => 8,
        (None, VideoCodec::H265 | VideoCodec::Av1) => {
            if source > 8 {
                10
            } else {
                8
            }
        }
    }
}

/// The width ffmpeg's `scale=-2:H` gives a `width` by `height` picture scaled to `to` high: the
/// even number nearest to the width that keeps its shape.
pub(crate) fn even_width(width: u32, height: u32, to: u32) -> u32 {
    let exact = u64::from(width) * u64::from(to);
    let pairs = (exact + u64::from(height)) / (2 * u64::from(height.max(1)));
    u32::try_from(pairs * 2).unwrap_or(u32::MAX).max(2)
}

/// The size to scale `video`'s pictures to where theirs is odd: the even one below. 4:2:0 H.264 and
/// H.265 show only whole pairs of rows and columns (H.264 7.4.2.1.1, H.265 7.4.3.2.1).
pub(crate) fn shown_even(video: &pieria_probe::Video) -> Option<[u32; 2]> {
    let size = [video.width, video.height];
    let even = size.map(|side| (side & !1).max(2));
    (even != size).then_some(even)
}

/// The subtitles to burn in, timed from the video's first picture: `offset_ns` is how far the
/// keyframe reading starts at comes after the stream's first.
pub(crate) fn script(o: &Options, offset_ns: Option<i64>) -> Result<Option<Script>, Failure> {
    let Some(file) = &o.subtitles else {
        return Ok(None);
    };
    let same = crate::gpu_decode::same_file(file, &o.file);
    let streams = burn::Streams {
        subtitles: o.subtitle_stream,
        video: same.then_some(o.video),
    };
    let limits = Limits::default();
    let mut script = Script::read_stream(file, streams, o.fonts.as_ref(), &limits)?;
    if o.format().whole() {
        crate::cut::whole(&crate::open(file)?, &limits)?;
    }
    script.offset_ns = offset_ns.unwrap_or(0);
    Ok(Some(script))
}

/// Where the audio written comes from.
pub(crate) enum Sound {
    /// Decoded and encoded again, the stream's first sample shown at this time in nanoseconds.
    Decoded(i64),
    /// Copied as it is.
    Copied(Box<Copying>),
}

impl Sound {
    /// Starts a thread in `scope` that sends the audio `o` asks for, for `run`; gives the queue
    /// its frames come through, and the thread.
    pub(crate) fn spawn<'scope>(
        &'scope self,
        scope: &'scope Scope<'scope, '_>,
        (name, wanted): (&'scope OsString, &'scope audio::Wanted),
        (source, file): (super::Media<'scope>, &'scope File<'_>),
        run: Run,
    ) -> Result<(Queue, ScopedJoinHandle<'scope, ()>), Failure> {
        match self {
            Self::Decoded(zero_ns) => audio::spawn(scope, name, wanted, (run, *zero_ns)),
            Self::Copied(copying) => copying.spawn(scope, (source, file), run),
        }
    }
}

/// Where the audio comes from, if any is asked for: refused with status 4 where the output
/// can't carry it, before anything is written.
pub(crate) fn sound(
    (source, file): (super::Media<'_>, &File<'_>),
    report: &Report,
    o: &Options,
) -> Result<Option<Sound>, Failure> {
    let Some(wanted) = &o.audio else {
        return Ok(None);
    };
    let mp4 = o.format() != Format::Ts;
    if wanted.codec == Become::Copy {
        let stream = audio_stream(report, wanted.stream)?;
        let copying = Copying::new((source, file), stream, mp4)?;
        return Ok(Some(Sound::Copied(Box::new(copying))));
    }
    if wanted.codec.lossless() && !mp4 {
        return Err(Failure::new(
            4,
            "MPEG-TS segments don't carry FLAC or ALAC (--format fmp4 does)",
        ));
    }
    audio_zero(source, file, report, o).map(|ns| Some(Sound::Decoded(ns)))
}

/// The stream `--audio` names by its place in `report`.
pub(crate) fn audio_stream(
    report: &Report,
    index: usize,
) -> Result<&pieria_probe::Stream, Failure> {
    report
        .streams
        .get(index)
        .filter(|s| matches!(s.details, Details::Audio(_)))
        .ok_or_else(|| Failure::new(2, "--audio names a stream that isn't audio"))
}

/// When the audio stream `o` asks for shows its first sample ([`first_sample_ns`]); 0 without one.
pub(crate) fn audio_zero(
    source: super::Media<'_>,
    file: &File<'_>,
    report: &Report,
    o: &Options,
) -> Result<i64, Failure> {
    let Some(wanted) = &o.audio else {
        return Ok(0);
    };
    first_sample_ns(source, file, audio_stream(report, wanted.stream)?)
}

/// When the audio stream's first sample is shown: a Matroska track's first block's time; in an
/// MP4 file, where its empty edits end ([`empty_edits_ns`]), as `pieria-audio` decodes from the
/// first edit that shows media and the video's times include the empty edits; in an AVI file, its
/// `dwStart`; in an ASF file, its first frame's time; in a transport or program stream, its first presentation time.
pub(crate) fn first_sample_ns(
    source: super::Media<'_>,
    file: &File<'_>,
    stream: &pieria_probe::Stream,
) -> Result<i64, Failure> {
    let mkv = match file {
        File::Matroska(mkv) => mkv,
        File::Mp4(movie) => {
            let track = movie.tracks.iter().find(|t| u64::from(t.id) == stream.id);
            return Ok(track.map_or(0, |t| empty_edits_ns(&t.edits, movie.timescale)));
        }
        File::Avi(avi, _) => {
            let place = usize::try_from(stream.id).ok();
            let stream = place.and_then(|place| avi.streams.get(place));
            return Ok(stream.map_or(0, |s| {
                let tick = (u64::from(s.scale), u64::from(s.rate));
                super::video::nanoseconds(i64::from(s.start), tick)
            }));
        }
        File::Asf(asf) => {
            let place = asf
                .streams
                .iter()
                .position(|s| u64::from(s.number) == stream.id);
            let mut first = 0;
            pieria_asf::each_frame(source, asf, place.as_slice(), 0, &Limits::default(), |f| {
                first = f.time;
                Ok(std::ops::ControlFlow::Break(()))
            })
            .map_err(failure)?;
            return Ok(super::video::nanoseconds(first, (1, 1000)));
        }
        File::Ts(ts) => {
            let first = pieria_remux::transport_time(ts, stream.id).unwrap_or(0);
            return Ok(super::video::nanoseconds(first, (1, 90_000)));
        }
        File::Ps(ps) => {
            let first = pieria_remux::program_time(ps, stream.id).unwrap_or(0);
            return Ok(super::video::nanoseconds(first, (1, 90_000)));
        }
    };
    let limits = Limits::default();
    let first = pieria_mkv::first_frames(source, mkv, &[stream.id], 1, &limits).map_err(failure)?;
    let scale = i64::try_from(mkv.info.timestamp_scale).unwrap_or(1_000_000);
    Ok(first
        .first()
        .map_or(0, |f| f.timestamp.saturating_mul(scale)))
}

/// How long an MP4 track's leading empty edits last, in nanoseconds: `edits`' durations are in
/// ticks of the movie's `timescale`.
pub(crate) fn empty_edits_ns(edits: &[pieria_mp4::Edit], timescale: u32) -> i64 {
    let ticks: u64 = edits
        .iter()
        .take_while(|e| e.media_time.is_none())
        .map(|e| e.duration)
        .fold(0, u64::saturating_add);
    let ns = u128::from(ticks) * 1_000_000_000 / u128::from(timescale.max(1));
    i64::try_from(ns).unwrap_or(i64::MAX)
}

/// The colour description the output's is made from: the probe's, but for VP9 its container's
/// own. The probe's takes VP9's matrix and range from its first frame, and tagging what VP9's
/// frames say is a change of behaviour not yet decided.
pub(crate) fn tagged(
    input: &super::video::Input<'_>,
    details: &pieria_probe::Video,
) -> Option<pieria_probe::Colour> {
    if input.codec == Codec::Vp9 {
        input.colour()
    } else {
        details.colour
    }
}

/// The colour of the pictures encoded, as the container describes it: BT.709 where tone-mapped,
/// else the source's, or HDR10's where that is made of Dolby Vision profile 5, with the matrix
/// `--matrix` names; none where the source says nothing.
pub(crate) fn colour(
    source: Option<&pieria_probe::Colour>,
    processing: &crate::gpu_decode::process::Wanted,
) -> Option<([u8; 3], bool)> {
    if processing.tonemap.is_some() {
        return Some(([1, 1, 1], false));
    }
    #[cfg(feature = "dolby-vision-5")]
    let made = profile_5::hdr10();
    #[cfg(feature = "dolby-vision-5")]
    let source = processing.dolby_vision.then_some(&made).or(source);
    let c = source?;
    let matrix = match processing.matrix {
        Some(pieria_gpu::picture::Matrix::Bt709) => 1,
        Some(pieria_gpu::picture::Matrix::Bt601) => 6,
        Some(pieria_gpu::picture::Matrix::Bt2020) => 9,
        None => c.matrix,
    };
    let codes = [c.primaries, c.transfer, matrix];
    (codes != [2, 2, 2]).then_some((codes, c.full_range.unwrap_or(false)))
}

/// The frame rate the encoder is told, as `[numerator, denominator]`: the stream's, or 24 a
/// second where it gives none.
pub(crate) fn frame_rate(rate: Option<(u64, u64)>) -> [u32; 2] {
    let fit = |v: u64| u32::try_from(v).ok().filter(|&v| v > 0);
    rate.and_then(|(n, d)| Some([fit(n)?, fit(d)?]))
        .unwrap_or([24, 1])
}

/// How often a whole file gets a keyframe, as Melete has ffmpeg force them.
pub(crate) const WHOLE_KEYFRAMES_NS: i64 = 6_000_000_000;

/// The longest stretch one encoder call takes, so what's held in memory stays bounded however
/// long a segment runs.
const MOST_CALL_NS: i64 = 20_000_000_000;

/// Where segments start, the one the run starts with, the last it must reach, and the most
/// pictures one encoder call takes; for a whole file, the interval segments start at instead.
pub(crate) struct Plan {
    pub(crate) starts: Vec<i64>,
    pub(crate) from: usize,
    pub(crate) last: Option<usize>,
    pub(crate) gop: u32,
    pub(crate) every: Option<i64>,
    /// Where the source turned out to be cut short: the segments end there. None for a whole
    /// file, which fails instead, as it would pass for complete.
    pub(crate) cut: Option<Cut>,
    /// How the pictures are turned to be shown upright, if they are ([`super::turning`]).
    pub(crate) turn: Option<Turn>,
}

impl Plan {
    /// The same, its pictures turned by `turn`.
    pub(crate) fn turned(self, turn: Option<Turn>) -> Self {
        Self { turn, ..self }
    }
}

/// The run's segments: those `--starts` gives, or for a whole file one at the first picture
/// [`WHOLE_KEYFRAMES_NS`] or more after the last one's first, from the first picture on,
/// whatever the file says of its length, but for what an MP4's edit list leaves out
/// ([`super::video::shown`]).
///
/// An AV1 call of Vulkan Video's takes at most 128 pictures (`pieria_gpu::encode::av1::MOST_FRAMES`),
/// each within 127 of its key frame: a longer segment gets another key frame part way, as one past
/// [`MOST_PICTURES`] does.
pub(crate) fn plan(o: &Options, frame_rate: [u32; 2]) -> Plan {
    let vulkan = (VideoCodec::Av1, Choice::Vulkan);
    let most = if (o.encoder.codec, o.encoder.choice) == vulkan {
        pieria_gpu::encode::av1::MOST_FRAMES
    } else {
        MOST_PICTURES
    };
    if !o.format().whole() {
        return Plan {
            starts: o.starts.clone(),
            from: o.from,
            last: Some(o.starts.len() - 1),
            gop: gop(&o.starts, o.from, frame_rate).min(most),
            every: None,
            cut: Some(Cut::default()),
            turn: None,
        };
    }
    Plan {
        // No audio is cut: it all goes in.
        starts: vec![i64::MIN],
        from: 0,
        last: None,
        gop: gop(&[0, WHOLE_KEYFRAMES_NS], 0, frame_rate).min(most),
        every: Some(WHOLE_KEYFRAMES_NS),
        cut: None,
        turn: None,
    }
}

/// Which segment each picture falls in, as `plan` says.
pub(crate) fn cuts(plan: &Plan) -> super::video::Cuts {
    match plan.every {
        Some(interval) => super::video::Cuts::every(interval),
        None => super::video::Cuts::new(plan.starts.clone(), plan.from),
    }
}

/// The most pictures one encoder call takes: the longest segment's, but at most
/// [`MOST_CALL_NS`]' worth, with two to spare; at least one, at most [`MOST_PICTURES`].
pub(crate) fn gop(starts: &[i64], from: usize, [num, den]: [u32; 2]) -> u32 {
    let longest = starts
        .iter()
        .skip(from)
        .zip(starts.iter().skip(from + 1))
        .map(|(a, b)| b.saturating_sub(*a))
        .max()
        .unwrap_or(6_000_000_000)
        .min(MOST_CALL_NS);
    let pictures = i128::from(longest) * i128::from(num) / (i128::from(den.max(1)) * 1_000_000_000);
    u32::try_from(pictures + 2)
        .unwrap_or(MOST_PICTURES)
        .clamp(1, MOST_PICTURES)
}

/// The video stream `--video` names and its decoder's codec.
pub(crate) fn video_stream(
    report: &Report,
    index: usize,
) -> Result<(&pieria_probe::Stream, Codec), Failure> {
    let stream = report
        .streams
        .get(index)
        .ok_or_else(|| Failure::new(2, "--video names a stream the file doesn't have"))?;
    let codec = match stream.codec {
        pieria_probe::Codec::H264 => Codec::H264,
        pieria_probe::Codec::Hevc => Codec::H265,
        pieria_probe::Codec::Av1 => Codec::Av1,
        pieria_probe::Codec::Vc1 => Codec::Vc1,
        pieria_probe::Codec::Vp8 => Codec::Vp8,
        pieria_probe::Codec::Vp9 => Codec::Vp9,
        // One decoder takes both; VA-API is only given MPEG-2, by its profile.
        pieria_probe::Codec::Mpeg1Video | pieria_probe::Codec::Mpeg2Video => Codec::Mpeg2,
        pieria_probe::Codec::Mpeg4Part2 => Codec::Mpeg4,
        _ => {
            return Err(unsupported(
                "transcoding video other than H.264, H.265, AV1, VC-1, VP8, VP9, MPEG-1, MPEG-2 or MPEG-4 Part 2",
            ));
        }
    };
    Ok((stream, codec))
}
