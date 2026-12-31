//! A remux's frames from an ASF file. ASF stores when each frame is decoded, in whole
//! milliseconds, and [`ShownOrder`] works out when each of the video's is shown. H.264 and HEVC
//! come after 4-byte lengths, as from AVI, whichever way the file holds them, and a VC-1 frame of
//! the Advanced profile without a start code is given one (`docs/observations/asf.md`).

use std::ops::ControlFlow;

use pieria_asf::{Asf, Format, Frame, Shown, ShownOrder, Stream, each_frame, keyframe_before};
use pieria_avi::{VideoCodec, video_codec};
use pieria_core::{Error, Limits, Source};
use pieria_headers::vc1;

use super::avi::{avc_record, hevc_record};
use super::transport::copy::length_prefixed;
use super::{Packet, Role, Start, Wanted};
use crate::Clock;
use crate::sample_times::Counted;

/// Every stream's clock: ASF counts milliseconds.
pub(crate) const CLOCK: Clock = Clock { timescale: 1000 };

/// How long before a keyframe is shown the sound beside it may start, in milliseconds: from when
/// it's decoded, and no stream holds a frame back so long.
const BEFORE: i64 = 2000;

/// The place among the file's streams of the one with ID `id`, its number.
pub(crate) fn place(asf: &Asf, id: u64) -> Result<usize, Error> {
    asf.streams
        .iter()
        .position(|s| u64::from(s.number) == id)
        .ok_or(unsupported("a stream the file doesn't have"))
}

/// The stream with ID `id`.
pub(crate) fn stream(asf: &Asf, id: u64) -> Result<&Stream, Error> {
    asf.streams
        .get(place(asf, id)?)
        .ok_or(unsupported("a stream the file doesn't have"))
}

/// What a decoder of video stream `id` is handed before its first frame, as
/// [`ShownOrder::setup`] gives it.
pub(crate) fn setup<S: Source + ?Sized>(
    source: &S,
    asf: &Asf,
    id: u64,
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    let order = ShownOrder::new(source, asf, place(asf, id)?, true, limits)?;
    Ok(order.setup().to_vec())
}

/// H.264 stream `id`'s configuration record, for samples of 4-byte lengths.
pub(crate) fn avc_config<S: Source + ?Sized>(
    source: &S,
    asf: &Asf,
    id: u64,
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    avc_record(&setup(source, asf, id, limits)?)
}

/// HEVC stream `id`'s configuration record, likewise.
pub(crate) fn hevc_config<S: Source + ?Sized>(
    source: &S,
    asf: &Asf,
    id: u64,
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    hevc_record(&setup(source, asf, id, limits)?, limits)
}

/// The first frame of stream `id`, if it has one.
fn first<S: Source + ?Sized>(
    source: &S,
    asf: &Asf,
    id: u64,
    limits: &Limits,
) -> Result<Option<Frame>, Error> {
    let mut first = None;
    each_frame(source, asf, &[place(asf, id)?], 0, limits, |f| {
        first = Some(f);
        Ok(ControlFlow::Break(()))
    })?;
    Ok(first)
}

/// The data of the first frame of stream `id`.
pub(crate) fn first_frame<S: Source + ?Sized>(
    source: &S,
    asf: &Asf,
    id: u64,
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    let first = first(source, asf, id, limits)?;
    first
        .map(|f| f.data)
        .ok_or(unsupported("a stream without frames"))
}

/// Where reading starts for a picture of video stream `video` shown at `pts` milliseconds: the data
/// packet the last keyframe shown by then begins in, and that keyframe's time; none where no
/// keyframe is.
pub fn asf_start<S: Source + ?Sized>(
    source: &S,
    asf: &Asf,
    video: u64,
    pts: i64,
    limits: &Limits,
) -> Result<Option<Start>, Error> {
    let found = keyframe_before(source, asf, place(asf, video)?, pts, limits)?;
    Ok(found.map(|k| Start {
        at: k.offset,
        keyframe_pts: k.time,
    }))
}

/// The number of the data packet a copy from the keyframe `start`, in packet number `from`, reads
/// stream `audio` from: one before which it has no frame for [`BEFORE`] the keyframe is shown.
fn audio_from<S: Source + ?Sized>(
    source: &S,
    asf: &Asf,
    audio: usize,
    (from, start): (u64, Start),
    limits: &Limits,
) -> Result<u64, Error> {
    let mut back = 1;
    let mut packet = from;
    while packet > 0 {
        let mut first = None;
        each_frame(source, asf, &[audio], packet, limits, |f| {
            first = Some(f.time);
            Ok(ControlFlow::Break(()))
        })?;
        if first.is_some_and(|time| time < start.keyframe_pts.saturating_sub(BEFORE)) {
            break;
        }
        packet = from.saturating_sub(back);
        back = back.saturating_mul(2);
    }
    Ok(packet)
}

/// The video being read.
struct Video {
    order: ShownOrder,
    place: usize,
    /// Whether its frames are split into NAL units.
    nal: bool,
    /// Whether they're VC-1's of the Advanced profile.
    vc1_advanced: bool,
    /// A copy from a keyframe, until it comes.
    waits_for: Option<Start>,
    /// Its presentation time, before which frames are left out.
    skip_before: Option<i64>,
}

impl Video {
    fn new<S: Source + ?Sized>(
        source: &S,
        asf: &Asf,
        id: u64,
        start: Option<Start>,
        limits: &Limits,
    ) -> Result<Self, Error> {
        let Format::Video(format) = &stream(asf, id)?.format else {
            return Err(unsupported("a stream that isn't video as video"));
        };
        let place = place(asf, id)?;
        let codec = video_codec(format.compression);
        let from_first = match start {
            Some(s) => first(source, asf, id, limits)?.is_some_and(|f| f.offset == s.at),
            None => true,
        };
        Ok(Self {
            order: ShownOrder::new(source, asf, place, from_first, limits)?,
            place,
            nal: matches!(codec, VideoCodec::H264 | VideoCodec::Hevc),
            vc1_advanced: format.compression.eq_ignore_ascii_case(b"WVC1"),
            waits_for: start,
            skip_before: start.map(|s| s.keyframe_pts),
        })
    }

    /// Hands on `shown`, as a decoder or a copy takes them.
    fn send(
        &self,
        shown: Vec<Shown>,
        each: &mut impl FnMut(Packet) -> Result<ControlFlow<()>, Error>,
    ) -> Result<ControlFlow<()>, Error> {
        for Shown { frame, time, .. } in shown {
            if self.skip_before.is_some_and(|k| time < k) {
                pieria_core::buffers::give(frame.data);
                continue;
            }
            let data = if self.nal {
                let data = length_prefixed(&self.order.units(&frame.data));
                pieria_core::buffers::give(frame.data);
                data
            } else if self.vc1_advanced && !frame.data.starts_with(&[0, 0, 1]) {
                [&[0, 0, 1, vc1::FRAME], &frame.data[..]].concat()
            } else {
                frame.data
            };
            let packet = Packet {
                role: Role::Video,
                pts: time,
                // Never later, whatever the file says.
                dts: frame.time.min(time),
                duration: None,
                keyframe: frame.keyframe,
                data,
            };
            if each(packet)?.is_break() {
                return Ok(ControlFlow::Break(()));
            }
        }
        Ok(ControlFlow::Continue(()))
    }
}

/// Calls `each` with every frame of `tracks`, from the file's start or from `start`, until the
/// file ends or `each` says to stop; video frames a few frames late, once the times they're shown
/// are known, in decode order. A copy from a keyframe leaves out frames shown before it, and takes
/// the audio from a little before the keyframe on, some of which may be stored before it.
pub(super) fn each<S: Source + ?Sized>(
    source: &S,
    asf: &Asf,
    tracks: Wanted,
    start: Option<Start>,
    limits: &Limits,
    mut counted: Option<&mut Counted>,
    each: &mut impl FnMut(Packet) -> Result<ControlFlow<()>, Error>,
) -> Result<(), Error> {
    let audio = tracks.audio.map(|id| place(asf, id)).transpose()?;
    let video = tracks.video;
    let mut video = video
        .map(|id| Video::new(source, asf, id, start, limits))
        .transpose()?;
    let from = start.map_or(0, |s| asf.packet_at(s.at));
    let from = match (start, audio) {
        (Some(start), Some(audio)) => audio_from(source, asf, audio, (from, start), limits)?,
        _ => from,
    };
    let places: Vec<usize> = video.iter().map(|v| v.place).chain(audio).collect();
    let mut stopped = false;
    each_frame(source, asf, &places, from, limits, |f| {
        let flow = match &mut video {
            Some(v) if v.place == f.stream => {
                if v.waits_for.is_some_and(|s| f.offset < s.at || !f.keyframe) {
                    return Ok(ControlFlow::Continue(()));
                }
                v.waits_for = None;
                let shown = v.order.push(f);
                v.send(shown, each)?
            }
            _ => {
                let mut packet = Packet {
                    role: Role::Audio,
                    pts: f.time,
                    dts: f.time,
                    duration: None,
                    keyframe: f.keyframe,
                    data: f.data,
                };
                // As from Matroska, audio before the keyframe keeps its stored times.
                let waits = video.as_ref().is_some_and(|v| v.waits_for.is_some());
                match counted.as_deref_mut() {
                    Some(c) if waits => c.keep(&mut packet),
                    Some(c) => c.count(&mut packet),
                    None => {}
                }
                each(packet)?
            }
        };
        stopped = flow.is_break();
        Ok(flow)
    })?;
    if let Some(v) = &mut video
        && !stopped
    {
        let rest = v.order.finish();
        return v.send(rest, each).map(drop);
    }
    Ok(())
}

/// Calls `each` with every frame of the video stream `id`, from the file's start.
pub(crate) fn each_video<S: Source + ?Sized>(
    source: &S,
    asf: &Asf,
    id: u64,
    limits: &Limits,
    mut frame: impl FnMut(Packet) -> Result<ControlFlow<()>, Error>,
) -> Result<(), Error> {
    let wanted = Wanted {
        video: Some(id),
        audio: None,
        reorder_frames: 0,
        frame_rate: (1, 1),
    };
    each(source, asf, wanted, None, limits, None, &mut frame)
}

fn unsupported(what: &'static str) -> Error {
    Error::Unsupported { at: 0, what }
}
