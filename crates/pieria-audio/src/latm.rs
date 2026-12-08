//! AAC in LATM: each LOAS frame's raw AAC frame, and the decoder its stream's first config
//! makes. Frames before a stream's first config use that config, as ffmpeg decodes them where
//! it found one ahead (transport streams) or its container gave one (Matroska's `A_MS/ACM`);
//! frames whose config describes another stream are stepped over, as an ADTS frame whose
//! header differs from the stream's is (`docs/decisions/aac-latm.md`).

use std::ops::ControlFlow;

use pieria_core::{Error, Limits, Source};
use pieria_headers::aac::AacConfig;
use pieria_headers::latm::{self, Demuxer, StreamMuxConfig};
use pieria_ts::TransportStream;

use crate::frames::{Frames, Tally};
use crate::sink::Sink;

/// A LATM stream's elements as they come, and the AudioSpecificConfig its decoder was made
/// from.
#[derive(Debug, Clone)]
pub(crate) struct Latm {
    demuxer: Demuxer,
    first: Option<AacConfig>,
}

impl Latm {
    /// A stream whose frames use `config` until one carries a config of their own.
    pub(crate) fn new(config: Option<StreamMuxConfig>) -> Self {
        Self {
            demuxer: config.map(Demuxer::with_config).unwrap_or_default(),
            first: None,
        }
    }

    /// The raw AAC frame of the LOAS frame `data` starts with and the bytes that frame took,
    /// making `decoder` from the config in force if there's none yet; true with them when it
    /// was made.
    pub(crate) fn frame(
        &mut self,
        data: &[u8],
        decoder: &mut Option<pieria_aac::Decoder>,
    ) -> Result<(&[u8], usize, bool), Error> {
        let loas = latm::parse_loas(data)?;
        let payload = self.demuxer.element(loas.element, true)?;
        let audio = payload.config.audio;
        let made = match self.first {
            Some(first) if first != audio => {
                return Err(Error::Invalid {
                    at: 0,
                    what: "a LATM config whose stream differs from the first",
                });
            }
            Some(_) => false,
            None => {
                *decoder = Some(pieria_aac::Decoder::from_config(&audio)?);
                self.first = Some(audio);
                true
            }
        };
        Ok((payload.data, loas.len, made))
    }
}

/// Decodes the LATM stream with packet ID `pid` of the transport stream in `source`: its LOAS
/// frames, read from its PES packets' run of bytes, each decoded as a container's packet, so
/// that one whose element doesn't decode is stepped over whole. Bytes that don't start a frame
/// are stepped over one at a time, as after damage; a frame cut short at the end is dropped.
pub(crate) fn decode_ts<S: Source + ?Sized>(
    source: &S,
    ts: &TransportStream,
    pid: u16,
    limits: &Limits,
    sink: &mut Sink<'_, '_>,
    tally: &mut Tally,
) -> Result<(), Error> {
    let mut frames = Frames::latm(first_config(source, ts, pid, limits)?);
    let mut data = Vec::new();
    pieria_ts::each_payload(source, ts, pid, limits, |p| {
        limits.allocation(data.len().saturating_add(p.data.len()) as u64, p.offset)?;
        data.extend_from_slice(&p.data);
        let mut at = 0;
        let mut flow = ControlFlow::Continue(());
        while let Some(rest) = data.get(at..).filter(|r| !r.is_empty()) {
            match latm::parse_loas(rest) {
                Ok(frame) => {
                    flow = frames.packet(rest.get(..frame.len).unwrap_or_default(), sink, tally)?;
                    at += frame.len;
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

/// The first StreamMuxConfig in the LOAS frames of the transport stream's packet ID `pid`, read
/// a PES packet at a time until one shows.
fn first_config<S: Source + ?Sized>(
    source: &S,
    ts: &TransportStream,
    pid: u16,
    limits: &Limits,
) -> Result<Option<StreamMuxConfig>, Error> {
    let mut held: Vec<u8> = Vec::new();
    let mut found = None;
    pieria_ts::each_payload(source, ts, pid, limits, |p| {
        limits.allocation(held.len().saturating_add(p.data.len()) as u64, p.offset)?;
        held.extend_from_slice(&p.data);
        let at;
        (found, at) = scan(&held);
        if found.is_some() {
            return Ok(ControlFlow::Break(()));
        }
        held.drain(..at.min(held.len()));
        Ok(ControlFlow::Continue(()))
    })?;
    Ok(found)
}

/// The first StreamMuxConfig in the LOAS frames `data` holds, or the bytes read through
/// without finding one: up to a frame cut short at the end. Bytes that don't start a frame are
/// stepped over one at a time.
fn scan(data: &[u8]) -> (Option<StreamMuxConfig>, usize) {
    let mut at = 0;
    while let Some(rest) = data.get(at..).filter(|r| !r.is_empty()) {
        match latm::parse_loas(rest) {
            Ok(frame) => {
                if let Some(config) = latm::first_config([frame.element]) {
                    return (Some(config), at);
                }
                at += frame.len;
            }
            Err(Error::Truncated { .. }) => break,
            Err(_) => at += 1,
        }
    }
    (None, at)
}
