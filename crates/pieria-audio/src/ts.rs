//! An audio stream of an MPEG transport stream, its PES packets decoded in file order: AC-3,
//! E-AC-3, DTS, AAC (ADTS), MP3 and TrueHD as one run of frames, whatever packets they were cut
//! into (TrueHD's without the AC-3 frames Blu-ray puts in the same packets),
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
use crate::unsupported;

/// Decodes the stream with packet ID `pid` of the transport stream in `source`, whose codec is
/// `codec`, and says how many samples per channel it handed out.
pub(crate) fn decode<S: Source + ?Sized>(
    source: &S,
    pid: u64,
    codec: &Codec,
    limits: &Limits,
    each: &mut Each<'_>,
) -> Result<u64, Error> {
    let ts = pieria_ts::read(source, limits)?;
    let pid = u16::try_from(pid).map_err(|_| Error::Invalid {
        at: 0,
        what: "a packet ID out of range",
    })?;
    let mut sink = Sink::new(each, Trim::default());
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
            frames.packet(&p.data, &mut sink, &mut tally)
        })?;
    } else {
        let mut stream = ByteStream::default();
        let mut stopped = false;
        let truehd = *codec == Codec::TrueHd;
        pieria_ts::each_payload(source, &ts, pid, limits, |p| {
            let data = if truehd { after_ac3(&p.data) } else { &p.data };
            stream.push(data, limits)?;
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

/// What follows the AC-3 or E-AC-3 frames `data` starts with: a Blu-ray TrueHD stream's
/// packets carry an AC-3 stream's frames too, ahead of its own access units.
fn after_ac3(data: &[u8]) -> &[u8] {
    let mut rest = data;
    while let Ok(frame) = pieria_headers::ac3::parse_syncframe(rest) {
        match rest.get(frame.size()..).filter(|_| frame.size() > 0) {
            Some(after) => rest = after,
            None => break,
        }
    }
    rest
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
    pieria_ts::each_payload(source, ts, pid, limits, |p| {
        limits.allocation(data.len().saturating_add(p.data.len()) as u64, p.offset)?;
        data.extend_from_slice(&p.data);
        let mut at = 0;
        let mut flow = ControlFlow::Continue(());
        while let Some(rest) = data.get(at..).filter(|r| !r.is_empty()) {
            match AccessUnit::parse(rest) {
                Ok(unit) => {
                    let packet = rest.get(unit.packet.clone()).unwrap_or_default();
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
        data.drain(..at.min(data.len()));
        Ok(flow)
    })?;
    Ok(())
}
