//! The files `pieria transcode` reads: Matroska, WebM, MP4, QuickTime, MPEG transport streams
//! (M2TS among them), program streams, AVI and ASF, and where in one a run from a later segment starts
//! reading.

use pieria_core::Limits;
use pieria_gpu::decode::Codec;
use pieria_probe::Container;
use pieria_remux::{File, Start, Tracks};

use super::options::Options;
use super::{hls, unsupported, vc1, video};
use crate::{Failure, failure};

/// The source, read as its container.
pub(crate) enum Read {
    Matroska(pieria_mkv::Matroska),
    Mp4(pieria_mp4::Movie),
    Avi(pieria_avi::Avi, pieria_avi::Index),
    Asf(pieria_asf::Asf),
    Ts(pieria_ts::TransportStream),
    Ps(pieria_ts::ps::ProgramStream),
}

impl Read {
    /// Reads `source`, a file of `container`; status 4 for one videos aren't read from.
    pub(crate) fn open(
        source: super::Media<'_>,
        container: &Container,
        limits: &Limits,
    ) -> Result<Self, Failure> {
        Ok(match container {
            Container::Matroska | Container::WebM => {
                Self::Matroska(pieria_mkv::read(source, limits).map_err(failure)?)
            }
            Container::Mp4 | Container::QuickTime => {
                Self::Mp4(pieria_mp4::read(source, limits).map_err(failure)?)
            }
            Container::MpegTs => Self::Ts(pieria_ts::read(source, limits).map_err(failure)?),
            Container::MpegPs => Self::Ps(pieria_ts::ps::read(source, limits).map_err(failure)?),
            Container::Avi => {
                let avi = pieria_avi::read(source, limits).map_err(failure)?;
                let index = pieria_avi::read_index(source, &avi, limits).map_err(failure)?;
                Self::Avi(avi, index)
            }
            Container::Asf => Self::Asf(pieria_asf::read(source, limits).map_err(failure)?),
            _ => {
                return Err(unsupported(
                    "transcoding from other than Matroska, MP4, a transport or program stream, AVI or ASF",
                ));
            }
        })
    }

    pub(crate) fn file(&self) -> File<'_> {
        match self {
            Self::Matroska(mkv) => File::Matroska(mkv),
            Self::Mp4(movie) => File::Mp4(movie),
            Self::Avi(avi, index) => File::Avi(avi, index),
            Self::Asf(asf) => File::Asf(asf),
            Self::Ts(ts) => File::Ts(ts),
            Self::Ps(ps) => File::Ps(ps),
        }
    }
}

/// Whether `file`'s times come from a clock that can start again or jump, with no index.
pub(crate) fn clocked(file: &File<'_>) -> bool {
    matches!(file, File::Ts(_) | File::Ps(_))
}

/// Where reading starts for a run from a later segment: the last keyframe shown at or before
/// its start, and that keyframe's time in nanoseconds. None from the first segment, or where no
/// keyframe comes before it. For VC-1 whose timestamps are decoding times, the keyframe before
/// that one ([`vc1::start_keyframe`]). A transport or program stream has no index: its keyframe is
/// found by halving the file ([`pieria_remux::transport_start`], [`pieria_remux::program_start`]),
/// and one whose clock is seen to jump back is refused whichever segment the run starts at. An ASF
/// file's keyframe is found from its index's entry before the time ([`pieria_remux::asf_start`]),
/// as listing every keyframe takes reading the whole file.
pub(crate) fn start(
    source: super::Media<'_>,
    file: &File<'_>,
    (stream, codec, tracks): (&pieria_probe::Stream, Codec, &Tracks),
    o: &Options,
) -> Result<Option<(Start, i64)>, Failure> {
    match file {
        File::Ts(ts) => pieria_remux::transport_rises(source, ts, tracks.video),
        File::Ps(_) if codec != Codec::Mpeg2 => {
            return Err(unsupported(
                "transcoding video other than MPEG-2 from a program stream",
            ));
        }
        File::Ps(ps) => pieria_remux::program_rises(ps),
        _ => Ok(()),
    }
    .map_err(failure)?;
    if o.from == 0 {
        return Ok(None);
    }
    let limits = Limits::default();
    let at = o.starts.get(o.from).copied().unwrap_or(0);
    if clocked(file) || matches!(file, File::Asf(_)) {
        return by_clock(source, file, tracks, at);
    }
    let list = pieria_probe::keyframes(source, &limits, Some(o.video)).map_err(failure)?;
    let (clock, _) = pieria_remux::clocks(file, tracks).map_err(failure)?;
    let start_at = |keyframe: &pieria_probe::Keyframe| {
        let ticks = hls::ticks(keyframe.pts_ns, clock.timescale);
        pieria_remux::start_at(source, file, tracks.video, ticks, &limits).map_err(failure)
    };
    let stamps: Vec<i64> = list.keyframes.iter().map(|k| k.pts_ns).collect();
    let delayed = |found: usize| match (codec, list.keyframes.get(found)) {
        (Codec::Vc1, Some(keyframe)) => {
            let input = video::Input {
                source,
                file,
                stream,
                codec,
                tracks: *tracks,
                start: Some(start_at(keyframe)?),
            };
            vc1::delayed(&input, &limits)
        }
        _ => Ok(None),
    };
    let chosen = vc1::start_keyframe(&stamps, at, &delayed)?;
    let Some(keyframe) = chosen.and_then(|i| list.keyframes.get(i)) else {
        return Ok(None);
    };
    let start = start_at(keyframe)?;
    let first = list.keyframes.first().map_or(0, |k| k.pts_ns);
    Ok(Some((start, keyframe.pts_ns.saturating_sub(first))))
}

/// [`start`] in a transport or program stream, or an ASF file, for a segment that starts at `at`.
fn by_clock(
    source: super::Media<'_>,
    file: &File<'_>,
    tracks: &Tracks,
    at: i64,
) -> Result<Option<(Start, i64)>, Failure> {
    let limits = Limits::default();
    let (clock, _) = pieria_remux::clocks(file, tracks).map_err(failure)?;
    let ticks = hls::ticks(at, clock.timescale);
    let found = match file {
        File::Ts(ts) => pieria_remux::transport_start(source, ts, tracks.video, ticks, &limits),
        File::Ps(ps) => pieria_remux::program_start(source, ps, tracks.video, ticks, &limits),
        File::Asf(asf) => pieria_remux::asf_start(source, asf, tracks.video, ticks, &limits),
        _ => Ok(None),
    };
    let Some(start) = found.map_err(failure)? else {
        return Ok(None);
    };
    // The first keyframe, which subtitles are timed from.
    let mut first = start.keyframe_pts;
    pieria_remux::each_packet(source, file, tracks, None, &limits, |packet| {
        Ok(if packet.keyframe {
            first = packet.pts;
            std::ops::ControlFlow::Break(())
        } else {
            std::ops::ControlFlow::Continue(())
        })
    })
    .map_err(failure)?;
    let after = start.keyframe_pts.saturating_sub(first);
    let after = video::nanoseconds(after, (1, u64::from(clock.timescale)));
    Ok(Some((start, after)))
}
