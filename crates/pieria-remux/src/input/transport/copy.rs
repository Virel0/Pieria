//! Reading a transport stream to copy it: whole pictures and audio frames, each with its time.
//!
//! Into MPEG-TS the pictures stay the Annex B access units they're stored as, with the parameter
//! sets in force put into a keyframe sent without any, as a segment is played from its keyframe.
//! Into fMP4 their NAL units each follow their length, and the sets must stay those of the first
//! keyframe, which the init segment holds (`docs/decisions/remux.md`).

use std::ops::ControlFlow;

use pieria_core::{Error, Limits, Source};
use pieria_headers::nal;
use pieria_probe::{Codec, Stream};
use pieria_ts::{Arrival, Payload, TransportStream, each_payload_of, first_pts_between};

use super::frames::{Cut, Cutter, Kind};
use super::sets::{Coding, Sets, Taken};
use super::{CLOCK, JUMPS_BACK, REORDER, is_keyframe, origin, stream, unsupported, unwrapped};
use crate::{Packet, Role, Start, Streams, Tracks};

/// How far into the file the first parameter sets, or the first audio frame, are looked for.
const HEADERS: u64 = 32 << 20;

/// How long before a later run's keyframe is shown its audio is read from, in ticks: past the
/// time between a picture's decoding and showing, by enough for the audio's frames to be found
/// and timed as they are when read from the start.
const RUN_IN: i64 = REORDER + CLOCK as i64;

/// The stretch first gone back from the keyframe for that audio, in bytes; doubled until it's
/// far enough.
const BACK: u64 = 256 << 10;

/// Which form frames are read in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Form {
    /// As an fMP4 fragment holds them.
    Fmp4,
    /// As a transport stream carries them.
    Ts,
}

/// The parameter sets the first keyframe of stream `id` is decoded with.
fn first_sets<S: Source + ?Sized>(
    source: &S,
    ts: &TransportStream,
    id: u64,
    limits: &Limits,
) -> Result<Sets, Error> {
    let (pid, kind) = stream(ts, id)?;
    let mut sets = Sets::new(Coding::of(kind)?);
    let mut found = false;
    each_payload_of(source, ts, &[pid], 0..HEADERS, limits, |p, how| {
        if !how.broken {
            for unit in nal::annex_b(&p.data) {
                sets.take(unit, limits);
            }
        }
        found = sets.complete() && (how.marked || is_keyframe(kind, &p.data));
        Ok(if found {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        })
    })?;
    if found {
        Ok(sets)
    } else {
        Err(unsupported("video without its parameter sets"))
    }
}

/// The configuration record of H.264 or HEVC stream `id`, for samples of 4-byte lengths, from the
/// parameter sets its first keyframe is decoded with.
pub(crate) fn record<S: Source + ?Sized>(
    source: &S,
    ts: &TransportStream,
    id: u64,
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    first_sets(source, ts, id, limits)?.record(limits)
}

/// The first whole frame of audio stream `stream`, and how its frames start.
fn first_cut<S: Source + ?Sized>(
    source: &S,
    ts: &TransportStream,
    audio: &Stream,
    limits: &Limits,
) -> Result<(Kind, Cut), Error> {
    let kind = Kind::of(&audio.codec)?;
    let (pid, _) = stream(ts, audio.id)?;
    let mut cutter = Cutter::new(kind, 0);
    let mut found = None;
    let mut read = 0u64;
    each_payload_of(source, ts, &[pid], 0..u64::MAX, limits, |p, _| {
        cutter.push(&p.data, p.pts, limits)?;
        while let Some(cut) = cutter.next(false, |t| unwrapped(origin(ts), t))? {
            if cut.head.known() {
                found = Some(cut);
                return Ok(ControlFlow::Break(()));
            }
        }
        read = read.saturating_add(u64::try_from(p.data.len()).unwrap_or(u64::MAX));
        Ok(if read > HEADERS {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        })
    })?;
    if found.is_none() && read <= HEADERS {
        found = cutter.next(true, |t| unwrapped(origin(ts), t))?;
    }
    let cut = found.filter(|c| c.head.known());
    let none = unsupported("audio whose frames can't be told apart in a transport stream");
    Ok((kind, cut.ok_or(none)?))
}

/// The first frame of audio stream `stream` as an fMP4 sample, and AAC's AudioSpecificConfig: what
/// the track is set up from. What fMP4 can't hold is refused.
pub(crate) fn audio_setup<S: Source + ?Sized>(
    source: &S,
    ts: &TransportStream,
    audio: &Stream,
    limits: &Limits,
) -> Result<(Vec<u8>, Vec<u8>), Error> {
    let (kind, cut) = first_cut(source, ts, audio, limits)?;
    let config = if kind == Kind::Adts {
        cut.aac_config()?.to_vec()
    } else {
        Vec::new()
    };
    let head = cut.head;
    Ok((cut.sample(kind, &head)?, config))
}

/// How MPEG-TS carries the audio stream `stream`, cut out of another transport stream.
pub(crate) fn carried<S: Source + ?Sized>(
    source: &S,
    ts: &TransportStream,
    audio: &Stream,
    limits: &Limits,
) -> Result<pieria_ts::Codec, Error> {
    let (kind, cut) = first_cut(source, ts, audio, limits)?;
    Ok(match (kind, &audio.codec) {
        (Kind::Adts, _) => pieria_ts::Codec::Adts,
        (Kind::Loas, _) => pieria_ts::Codec::AacLatm,
        (Kind::Ac3, Codec::Ac3) => pieria_ts::Codec::Ac3,
        (Kind::Ac3, _) => pieria_ts::Codec::Eac3,
        (Kind::Mpeg, _) => pieria_ts::Codec::Mp3 {
            sample_rate: cut.head.rate(),
        },
    })
}

/// Where a copy reads the video from to start at the keyframe of stream `id` shown at
/// `keyframe_pts`, in ticks on the file's timeline: that keyframe, or where it was sent without
/// the parameter sets it's decoded with, the last one before it that has them.
/// [`each_transport_packet`] refuses a time no keyframe is shown at.
pub fn transport_copy_start<S: Source + ?Sized>(
    source: &S,
    ts: &TransportStream,
    id: u64,
    keyframe_pts: i64,
    limits: &Limits,
) -> Result<Start, Error> {
    let found = super::transport_start(source, ts, id, keyframe_pts, limits)?;
    Ok(Start {
        at: found.map_or(0, |s| s.at),
        keyframe_pts,
    })
}

/// A byte before `key` from which the audio of stream `pid` starts at `time` or before, or the
/// file's start.
fn audio_from<S: Source + ?Sized>(
    source: &S,
    ts: &TransportStream,
    pid: u16,
    (key, time): (u64, i64),
) -> Result<u64, Error> {
    let origin = origin(ts);
    let mut back = BACK;
    loop {
        let from = key.saturating_sub(back);
        let first = first_pts_between(source, ts, pid, from..key)?;
        if from == 0 || first.is_some_and(|t| unwrapped(origin, t) <= time) {
            return Ok(from);
        }
        back = back.saturating_mul(2);
    }
}

/// Calls `each` with the frames of `tracks`, which `streams` reports, in `form`: the video's from
/// the keyframe `start` names, or from its first, and the audio's from before that, or from the
/// file's start. Each track's come in order; the caller puts the two in order between them.
///
/// Refused as it's met: a clock that falls, a picture that doesn't say when it's decoded and is
/// shown before one stored sooner, a packet of several pictures, and in fMP4 anything the first
/// frames' setup doesn't describe.
pub fn each_transport_packet<S: Source + ?Sized>(
    source: &S,
    ts: &TransportStream,
    (tracks, streams): (&Tracks, &Streams<'_>),
    (form, start): (Form, Option<Start>),
    limits: &Limits,
    mut each: impl FnMut(Packet) -> Result<ControlFlow<()>, Error>,
) -> Result<(), Error> {
    let (pid, kind) = stream(ts, tracks.video)?;
    let mut pictures = Pictures {
        kind,
        sets: match form {
            Form::Fmp4 => first_sets(source, ts, tracks.video, limits)?,
            Form::Ts => Sets::new(Coding::of(kind)?),
        },
        form,
        start,
        started: false,
        stated: false,
        latest: None,
        room: source.size().unwrap_or(u64::MAX),
        origin: origin(ts),
        limits: *limits,
    };
    let mut sound = match (tracks.audio, streams.audio) {
        (Some(_), Some(audio)) => {
            let (kind, first) = first_cut(source, ts, audio, limits)?;
            let (pid, _) = stream(ts, audio.id)?;
            let cutter = Cutter::new(kind, first.head.rate());
            Some((pid, cutter, kind, first.head))
        }
        _ => None,
    };
    let audio = sound.as_ref().map(|s| s.0);
    let video_from = start.map_or(0, |s| s.at);
    let from = match (start, audio) {
        (Some(s), Some(audio)) => {
            let time = s.keyframe_pts.saturating_sub(RUN_IN);
            audio_from(source, ts, audio, (s.at, time))?
        }
        _ => video_from,
    };
    let pids: Vec<u16> = std::iter::once(pid).chain(audio).collect();
    let mut held: Option<Held> = None;
    let mut stopped = false;
    let origin = origin(ts);
    each_payload_of(source, ts, &pids, from..u64::MAX, limits, |p, how| {
        let mut flow = ControlFlow::Continue(());
        if let Some((_, cutter, kind, first)) = sound.as_mut().filter(|s| s.0 == p.pid) {
            cutter.push(&p.data, p.pts, limits)?;
            while let Some(cut) = cutter.next(false, |t| unwrapped(origin, t))? {
                flow = each(heard(cut, form, *kind, first)?)?;
                if flow.is_break() {
                    break;
                }
            }
        } else if p.offset >= video_from
            && let Some(whole) = Held::take(&mut held, p, how, limits)?
            && let Some(packet) = pictures.packet(whole)?
        {
            flow = each(packet)?;
        }
        stopped = flow.is_break();
        Ok(flow)
    })?;
    if stopped {
        return Ok(());
    }
    if let Some(last) = held.take()
        && let Some(packet) = pictures.packet(last)?
        && each(packet)?.is_break()
    {
        return Ok(());
    }
    if let Some((_, cutter, kind, first)) = &mut sound {
        while let Some(cut) = cutter.next(true, |t| unwrapped(origin, t))? {
            if each(heard(cut, form, *kind, first)?)?.is_break() {
                return Ok(());
            }
        }
    }
    if start.is_some() && !pictures.started {
        return Err(NO_KEYFRAME);
    }
    Ok(())
}

const NO_KEYFRAME: Error = Error::Invalid {
    at: 0,
    what: "a start time that isn't a keyframe of the file",
};

/// An audio frame as a copy's.
fn heard(cut: Cut, form: Form, kind: Kind, first: &super::frames::Head) -> Result<Packet, Error> {
    Ok(Packet {
        role: Role::Audio,
        pts: cut.time,
        dts: cut.time,
        duration: None,
        keyframe: true,
        data: match form {
            Form::Fmp4 => cut.sample(kind, first)?,
            Form::Ts => cut.data,
        },
    })
}

/// A picture being put together: a packet with a time, and those after it without.
struct Held {
    pts: u64,
    dts: Option<u64>,
    marked: bool,
    /// Whether part of it was lost.
    broken: bool,
    data: Vec<u8>,
}

impl Held {
    /// Takes the video's next packet into `held`, and gives back the picture it completes.
    fn take(
        held: &mut Option<Self>,
        p: &Payload,
        how: Arrival,
        limits: &Limits,
    ) -> Result<Option<Self>, Error> {
        let Some(pts) = p.pts else {
            // What comes before the first time belongs to a picture that was cut.
            if let Some(h) = held {
                let whole = h.data.len().saturating_add(p.data.len());
                limits.allocation(u64::try_from(whole).unwrap_or(u64::MAX), p.offset)?;
                h.data.extend_from_slice(&p.data);
                h.broken |= how.broken;
            }
            return Ok(None);
        };
        let mut data = pieria_core::buffers::take(p.data.len());
        data.copy_from_slice(&p.data);
        Ok(held.replace(Self {
            pts,
            dts: p.dts,
            marked: how.marked,
            broken: how.broken,
            data,
        }))
    }
}

/// Makes a copy's video frames of the pictures read.
struct Pictures {
    kind: u8,
    sets: Sets,
    form: Form,
    start: Option<Start>,
    /// Whether the keyframe the copy starts at has come.
    started: bool,
    /// Whether a picture has said when it's decoded, apart from when it's shown.
    stated: bool,
    /// When the last picture is decoded.
    latest: Option<i64>,
    /// How many more bytes of parameter sets may be put into keyframes sent without them: as many
    /// as the file has, so that a small file with long sets doesn't make a huge copy.
    room: u64,
    origin: u64,
    limits: Limits,
}

impl Pictures {
    /// The frame that `whole` is, or none where the copy hasn't started or nothing of it is left.
    fn packet(&mut self, whole: Held) -> Result<Option<Packet>, Error> {
        let pts = unwrapped(self.origin, whole.pts);
        let dts = unwrapped(self.origin, whole.dts.unwrap_or(whole.pts));
        self.stated |= whole.dts.is_some();
        self.rises(dts)?;
        let keyframe = whole.marked || is_keyframe(self.kind, &whole.data);
        let units = nal::annex_b(&whole.data);
        // Of a damaged picture, a set may be cut short.
        let mut changed = false;
        for unit in units.iter().filter(|_| !whole.broken) {
            changed |= self.sets.take(unit, &self.limits) == Taken::New;
        }
        if changed && self.form == Form::Fmp4 {
            return Err(unsupported(
                "parameter sets that change part way through a transport stream, in fMP4",
            ));
        }
        if !self.started {
            let here = self.start.is_none_or(|s| s.keyframe_pts == pts);
            if !(keyframe && here) {
                let past = |s: Start| dts > s.keyframe_pts.saturating_add(REORDER);
                return if self.start.is_some_and(past) {
                    Err(NO_KEYFRAME)
                } else {
                    Ok(None)
                };
            }
            self.started = true;
        }
        if units.is_empty() {
            return Ok(None);
        }
        if !whole.broken {
            self.whole_picture(&whole.data, &units)?;
        }
        let lacks_sets = keyframe && self.sets.complete() && !self.sets.all_in(&units);
        let data = match self.form {
            Form::Fmp4 => {
                // An `hvc1` track has its parameter sets in its setup alone, as ffmpeg writes it.
                let mut units = units;
                units.retain(|u| self.sets.coding == Coding::H264 || !self.sets.is_set(u));
                let data = length_prefixed(&units);
                pieria_core::buffers::give(whole.data);
                data
            }
            Form::Ts if lacks_sets => self.with_sets(&units)?,
            Form::Ts => whole.data,
        };
        Ok(Some(Packet {
            role: Role::Video,
            pts,
            dts,
            duration: None,
            keyframe,
            data,
        }))
    }

    /// Refuses a picture decoded at `dts` before the last.
    fn rises(&mut self, dts: i64) -> Result<(), Error> {
        let latest = *self.latest.get_or_insert(dts);
        if dts >= latest {
            self.latest = Some(dts);
            return Ok(());
        }
        // A picture without a decoding time is decoded when it's shown (H.222.0, 2.4.3.7), but
        // some muxers leave it out where pictures are shown out of order too.
        Err(unsupported(
            if self.stated || dts < latest.saturating_sub(REORDER) {
                JUMPS_BACK
            } else {
                "copying video that doesn't say when it's decoded"
            },
        ))
    }

    /// Refuses `data` where it isn't one picture, from its start: the others have no times.
    fn whole_picture(&self, data: &[u8], units: &[&[u8]]) -> Result<(), Error> {
        let zeros = data.iter().take_while(|&&b| b == 0).count();
        if zeros < 2 || data.get(zeros) != Some(&1) {
            return Err(unsupported(
                "copying video whose pictures don't start with their packets",
            ));
        }
        if !self.sets.one_picture(units, &self.limits) {
            return Err(unsupported("copying video with several pictures a packet"));
        }
        Ok(())
    }

    /// The access unit of `units` with the parameter sets in force after its delimiter, or first
    /// where it has none.
    fn with_sets(&mut self, units: &[&[u8]]) -> Result<Vec<u8>, Error> {
        let sets = self.sets.annex_b();
        let len = u64::try_from(sets.len()).unwrap_or(u64::MAX);
        self.room = self.room.checked_sub(len).ok_or(Error::Invalid {
            at: 0,
            what: "parameter sets that copied into each keyframe hold more bytes than the file",
        })?;
        let delimiter = units.first().filter(|u| {
            u.first().is_some_and(|&b| match self.sets.coding {
                Coding::H264 => b & 0x1F == 9,
                Coding::Hevc => b >> 1 == 35,
            })
        });
        let mut out = Vec::new();
        if let Some(unit) = delimiter {
            out.extend_from_slice(&[0, 0, 0, 1]);
            out.extend_from_slice(unit);
        }
        out.extend_from_slice(&sets);
        for unit in units.iter().skip(usize::from(delimiter.is_some())) {
            out.extend_from_slice(&[0, 0, 0, 1]);
            out.extend_from_slice(unit);
        }
        Ok(out)
    }
}

/// `units`, each after its length in 4 bytes, as MP4 and the MPEG-TS writer take them.
pub(crate) fn length_prefixed(units: &[&[u8]]) -> Vec<u8> {
    let len: usize = units.iter().map(|u| u.len().saturating_add(4)).sum();
    let mut out = pieria_core::buffers::take(len);
    out.clear();
    for unit in units {
        out.extend_from_slice(&u32::try_from(unit.len()).unwrap_or(u32::MAX).to_be_bytes());
        out.extend_from_slice(unit);
    }
    out
}

#[cfg(test)]
mod tests;
