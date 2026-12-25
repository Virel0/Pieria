//! An audio stream of an MPEG transport stream, its PES packets decoded in file order: AC-3,
//! E-AC-3, DTS, AAC (ADTS), MP3 and TrueHD as one run of frames, whatever packets they were cut
//! into (TrueHD's without the AC-3 frames Blu-ray puts in the same packets, before and between
//! its access units),
//! Opus likewise as a run of access units, AAC in LATM as a run of LOAS frames, and Blu-ray
//! LPCM a packet at a time.

use std::ops::ControlFlow;

use pieria_core::{Error, Limits, Source};
use pieria_opus::ts::AccessUnit;
use pieria_pcm::tracks::BluRayDecoder;
use pieria_probe::Codec;
use pieria_ts::TransportStream;

use crate::frames::{ByteStream, Frames, Tally};
use crate::sink::{Each, Sink, Trim};
use crate::stream::Stamps;
use crate::unsupported;
use crate::window::Seek;

/// Decodes the stream with packet ID `pid` of the transport stream in `source`, whose codec is
/// `codec`, and says how many samples per channel it handed out. Where `seek` asks, the first
/// block is placed by the presentation time of the first packet with one, and later ones by
/// counting.
pub(crate) fn decode<S: Source + ?Sized>(
    source: &S,
    pid: u64,
    codec: &Codec,
    limits: &Limits,
    seek: &Seek<'_>,
    each: &mut Each<'_>,
) -> Result<u64, Error> {
    let ts = pieria_ts::read(source, limits)?;
    let pid = u16::try_from(pid).map_err(|_| Error::Invalid {
        at: 0,
        what: "a packet ID out of range",
    })?;
    let mut sink = Sink::new(each, Trim::default());
    seek.tell(&mut sink);
    let mut streams = ts.programs.iter().flat_map(|p| &p.streams);
    sink.times_from(streams.find(|s| s.pid == pid).and_then(|s| s.first_pts));
    if seek.from_ns.is_some() {
        place_first(source, &ts, pid, limits, &mut sink)?;
    }
    let mut tally = Tally::default();
    if *codec == Codec::Opus {
        opus(source, &ts, pid, limits, &mut sink, &mut tally)?;
        tally.verdict()?;
        return Ok(sink.samples);
    }
    if *codec == Codec::AacLatm {
        crate::latm::decode_ts(source, &ts, pid, limits, &mut sink, &mut tally)?;
        tally.verdict()?;
        return Ok(sink.samples);
    }
    let mut frames = match codec {
        Codec::Ac3 | Codec::Eac3 => Frames::ac3(),
        Codec::Dts => Frames::dts(),
        Codec::TrueHd => Frames::truehd(),
        Codec::Aac => Frames::adts(),
        Codec::Mp3 | Codec::Mp2 | Codec::Mp1 => Frames::mp3(),
        Codec::Pcm => Frames::BluRay(BluRayDecoder::new(*limits), None),
        _ => return Err(unsupported("a codec Pieria doesn't decode")),
    };
    if matches!(frames, Frames::BluRay(..)) {
        pieria_ts::each_payload(source, &ts, pid, limits, |p| {
            if let Some(pts) = p.pts {
                sink.state(pts);
            }
            frames.packet(&p.data, &mut sink, &mut tally)
        })?;
    } else {
        let mut stream = ByteStream::default();
        let mut stopped = false;
        let truehd = *codec == Codec::TrueHd;
        pieria_ts::each_payload(source, &ts, pid, limits, |p| {
            let data = if truehd {
                without_ac3(&frames, &p.data)
            } else {
                std::borrow::Cow::Borrowed(p.data.as_slice())
            };
            stream.push_stated(&data, p.pts, limits)?;
            let flow = stream.drain(&mut frames, &mut sink, &mut tally, false)?;
            stopped = flow.is_break();
            Ok(flow)
        })?;
        if !stopped {
            let _ = stream.drain(&mut frames, &mut sink, &mut tally, true)?;
        }
    }
    tally.verdict()?;
    Ok(sink.samples)
}

/// Places the stream's first block at the presentation time of its first packet that gives
/// one, as the nearest sample at the rate its first block decodes at.
fn place_first<S: Source + ?Sized>(
    source: &S,
    ts: &TransportStream,
    pid: u16,
    limits: &Limits,
    sink: &mut Sink<'_, '_>,
) -> Result<(), Error> {
    let mut first = None;
    pieria_ts::each_payload(source, ts, pid, limits, |p| {
        first = p.pts;
        Ok(if first.is_some() {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        })
    })?;
    if let Some(pts) = first {
        sink.place_at_time(pts, CLOCK);
    }
    Ok(())
}

/// A transport stream's clock, in ticks a second.
const CLOCK: u64 = 90_000;

/// A Blu-ray TrueHD stream's PES payload without the AC-3 or E-AC-3 frames its packets also
/// carry: those at its start, and those between whole TrueHD access units after them. A unit
/// whose checks pass is never taken for an AC-3 frame. Where neither starts, the rest is kept
/// as it is: the tail of a unit cut across packets, which the stream decodes as it comes.
fn without_ac3<'a>(frames: &Frames, data: &'a [u8]) -> std::borrow::Cow<'a, [u8]> {
    let mut kept: Option<Vec<u8>> = None;
    let mut at = 0;
    while let Some(rest) = data.get(at..).filter(|r| !r.is_empty()) {
        if let Some(len) = frames.truehd_unit(rest) {
            if let Some(kept) = kept.as_mut() {
                kept.extend_from_slice(rest.get(..len).unwrap_or_default());
            }
            at += len;
            continue;
        }
        let ac3 = pieria_headers::ac3::parse_syncframe(rest)
            .ok()
            .map(|f| f.size())
            .filter(|&size| size > 0 && size <= rest.len());
        let Some(size) = ac3 else {
            break;
        };
        kept.get_or_insert_with(|| data.get(..at).unwrap_or_default().to_vec());
        at += size;
    }
    match kept {
        None => std::borrow::Cow::Borrowed(data),
        Some(mut kept) => {
            kept.extend_from_slice(data.get(at..).unwrap_or_default());
            std::borrow::Cow::Owned(kept)
        }
    }
}

/// Decodes the Opus stream with packet ID `pid`, its access units read from its PES packets' run
/// of bytes, each decoded as a container's packet. Bytes that don't start an access unit are
/// stepped over one at a time, as after damage; one cut short at the end is dropped. The
/// control headers' trims aren't applied, as ffmpeg doesn't apply them
/// (`docs/observations/opus-in-containers.md`).
fn opus<S: Source + ?Sized>(
    source: &S,
    ts: &TransportStream,
    pid: u16,
    limits: &Limits,
    sink: &mut Sink<'_, '_>,
    tally: &mut Tally,
) -> Result<(), Error> {
    let (tag, extension) = pieria_opus::ts::DESCRIPTOR_TAG;
    let code = ts
        .programs
        .iter()
        .flat_map(|p| &p.streams)
        .filter(|s| s.pid == pid)
        .flat_map(|s| &s.descriptors)
        .find(|d| d.tag == tag && d.data.first() == Some(&extension))
        .and_then(|d| d.data.get(1).copied())
        .ok_or(unsupported(
            "Opus in a transport stream without its descriptor",
        ))?;
    let mut frames = Frames::opus(&pieria_opus::ts::config(code)?)?;
    let mut data = Vec::new();
    let mut stamps = Stamps::default();
    pieria_ts::each_payload(source, ts, pid, limits, |p| {
        limits.allocation(data.len().saturating_add(p.data.len()) as u64, p.offset)?;
        stamps.note(data.len(), p.pts);
        data.extend_from_slice(&p.data);
        let mut at = 0;
        let mut flow = ControlFlow::Continue(());
        while let Some(rest) = data.get(at..).filter(|r| !r.is_empty()) {
            match AccessUnit::parse(rest) {
                Ok(unit) => {
                    let packet = rest.get(unit.packet.clone()).unwrap_or_default();
                    if let Some(pts) = stamps.at(at) {
                        sink.state(pts);
                    }
                    flow = frames.packet(packet, sink, tally)?;
                    at += unit.len();
                    if flow.is_break() {
                        break;
                    }
                }
                Err(Error::Truncated { .. }) => break,
                Err(_) => at += 1,
            }
        }
        let read = at.min(data.len());
        data.drain(..read);
        stamps.drop(read);
        Ok(flow)
    })?;
    Ok(())
}

#[cfg(test)]
mod tests;
