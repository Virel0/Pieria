//! AAC in LATM: each LOAS frame's raw AAC frame, and the decoder its stream's first config
//! makes (`docs/decisions/aac-latm.md`). Frames before a stream's first config use the
//! stream's, as ffmpeg decodes them where it found one ahead (transport streams: there the
//! first one repeated, so that a damaged one isn't taken) or its container gave one
//! (Matroska's `A_MS/ACM`). An element that doesn't read, or whose config describes
//! another stream once, is stepped over as damage, the config in force kept; a second config
//! like that one is a change of stream, which ends the stream as unsupported, so that a host
//! hands it to ffmpeg instead of getting a shorter stream.

use std::ops::ControlFlow;

use pieria_core::{Error, Limits, Source};
use pieria_headers::aac::AacConfig;
use pieria_headers::latm::{self, Demuxer, Scan, StreamMuxConfig};
use pieria_ts::TransportStream;

use crate::frames::{Frames, Tally};
use crate::sink::Sink;
use crate::stream::Stamps;

/// How far into a transport stream's LATM payloads its first config is looked for: far past
/// any config interval seen (ffmpeg's muxer sends one every 20 frames, under 40 KB at 640
/// kbit/s).
const CONFIG_SEARCH: usize = 1 << 20;

/// What of a config tells one stream from another: what the decoder is made from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Kind {
    object_type: u8,
    sample_rate: u32,
    channel_configuration: u8,
    channels: Option<u8>,
    /// Whether SBR is signalled present: an absent or unsaid one is decided by the frames.
    sbr: bool,
    sbr_sample_rate: Option<u32>,
    ps: bool,
}

impl Kind {
    fn of(c: &AacConfig) -> Self {
        let sbr = c.sbr == Some(true);
        Self {
            // AAC SSR's config decodes as LC's (`docs/observations/aac-latm.md`): no change.
            object_type: if c.object_type == 3 { 2 } else { c.object_type },
            sample_rate: c.sample_rate,
            channel_configuration: c.channel_configuration,
            channels: c.channels,
            sbr,
            sbr_sample_rate: c.sbr_sample_rate.filter(|_| sbr),
            ps: c.ps,
        }
    }
}

/// A LATM stream's elements as they come, the stream's config, and a config unlike it seen
/// once since the stream's own was last seen.
#[derive(Debug, Clone)]
pub(crate) struct Latm {
    demuxer: Demuxer,
    stream: Option<StreamMuxConfig>,
    other: Option<Kind>,
    /// Whether a frame has decoded with the stream's config: until one has, a config unlike it
    /// replaces it, as the stream's may have come from a damaged element.
    proven: bool,
    /// The stream's config before this element's replaced it, restored if its frame fails.
    replaced: Option<StreamMuxConfig>,
}

impl Latm {
    /// A stream whose config is `config`, if known ahead of its frames; else the first config
    /// they carry.
    pub(crate) fn new(config: Option<StreamMuxConfig>) -> Self {
        Self {
            demuxer: config.map(Demuxer::with_config).unwrap_or_default(),
            stream: config,
            other: None,
            proven: false,
            replaced: None,
        }
    }

    /// Notes that a frame decoded with the stream's config.
    pub(crate) fn decoded(&mut self) {
        self.proven = true;
        self.replaced = None;
    }

    /// Notes that the frame [`Latm::frame`] gave last didn't decode. If its element's config
    /// had replaced the stream's, the stream's comes back, as ffmpeg keeps decoding the frames
    /// after with the config it had (`docs/observations/aac-latm.md`, "Damage").
    pub(crate) fn failed(&mut self, decoder: &mut Option<pieria_aac::Decoder>) {
        if let Some(before) = self.replaced.take() {
            self.stream = Some(before);
            self.demuxer.set_config(Some(before));
            *decoder = None;
        }
    }

    /// The raw AAC frame of the LOAS frame `data` starts with and the bytes that frame took,
    /// making `decoder` from the stream's config if there's none yet; true with them when it
    /// was made. An element whose config is unlike the stream's is stepped over, the stream's
    /// kept in force; a second like it ends the stream as unsupported.
    pub(crate) fn frame(
        &mut self,
        data: &[u8],
        decoder: &mut Option<pieria_aac::Decoder>,
    ) -> Result<(&[u8], usize, bool), Error> {
        self.replaced = None;
        let loas = latm::parse_loas(data).map_err(damage)?;
        let before = self.demuxer.config().copied();
        let read = self.demuxer.element(loas.element, true).map(|p| p.config);
        let config = match read {
            Ok(config) => config,
            Err(e) => {
                self.demuxer.set_config(self.stream.or(before));
                return Err(damage(e));
            }
        };
        let kind = Kind::of(&config.audio);
        let mut stream = *self.stream.get_or_insert(config);
        if Kind::of(&stream.audio) != kind && !self.proven {
            self.replaced = Some(stream);
            (stream, self.stream, *decoder) = (config, Some(config), None);
        }
        if Kind::of(&stream.audio) == kind {
            self.other = None;
        } else {
            self.demuxer.set_config(Some(stream));
            if self.other.replace(kind) == Some(kind) {
                return Err(Error::Unsupported {
                    at: 0,
                    what: "a LATM stream whose config changes",
                });
            }
            return Err(Error::Invalid {
                at: 0,
                what: "a LATM config unlike the stream's",
            });
        }
        let made = decoder.is_none();
        if made {
            // A config not proven by a decoded frame may be damage.
            match pieria_aac::Decoder::from_config(&stream.audio) {
                Ok(made) => *decoder = Some(made),
                Err(e) if self.proven => return Err(e),
                Err(e) => {
                    self.failed(decoder);
                    return Err(damage(e));
                }
            }
        }
        Ok((self.demuxer.payload(), loas.len, made))
    }
}

/// An element's error as damage to step over: a field past its end, or a config that doesn't
/// read, isn't the whole stream's refusal.
fn damage(e: Error) -> Error {
    match e {
        Error::Unsupported { what, .. } | Error::Invalid { what, .. } => {
            Error::Invalid { at: 0, what }
        }
        Error::Truncated { .. } => Error::Invalid {
            at: 0,
            what: "a LOAS frame cut short",
        },
        other => other,
    }
}

/// Decodes the LATM stream with packet ID `pid` of the transport stream in `source`: its LOAS
/// frames, read from its PES packets' run of bytes as [`latm::scan_loas`] finds them, each
/// decoded as a container's packet, so that one whose element doesn't decode is stepped over
/// whole. A stream without a config in its first MiB is refused.
pub(crate) fn decode_ts<S: Source + ?Sized>(
    source: &S,
    ts: &TransportStream,
    pid: u16,
    limits: &Limits,
    sink: &mut Sink<'_, '_>,
    tally: &mut Tally,
) -> Result<(), Error> {
    let config = first_config(source, ts, pid, limits)?.ok_or(Error::Unsupported {
        at: 0,
        what: "LATM without a config in its first MiB",
    })?;
    let mut frames = Frames::latm(Some(config));
    let mut data = Vec::new();
    let mut stamps = Stamps::default();
    let mut synced = true;
    let mut stopped = false;
    pieria_ts::each_payload(source, ts, pid, limits, |p| {
        limits.allocation(data.len().saturating_add(p.data.len()) as u64, p.offset)?;
        stamps.note(data.len(), p.pts);
        data.extend_from_slice(&p.data);
        let held = (&mut data, &mut stamps);
        let flow = run(held, &mut synced, false, &mut frames, sink, tally)?;
        stopped = flow.is_break();
        Ok(flow)
    })?;
    if !stopped {
        let held = (&mut data, &mut stamps);
        let _ = run(held, &mut synced, true, &mut frames, sink, tally)?;
    }
    Ok(())
}

/// Decodes the frames `data` holds, as far as it can tell them (to its end at the stream's
/// `end`), and drops the bytes it read through.
fn run(
    (data, stamps): (&mut Vec<u8>, &mut Stamps),
    synced: &mut bool,
    end: bool,
    frames: &mut Frames,
    sink: &mut Sink<'_, '_>,
    tally: &mut Tally,
) -> Result<ControlFlow<()>, Error> {
    let mut at = 0;
    let mut flow = ControlFlow::Continue(());
    while flow.is_continue() {
        let rest = data.get(at..).unwrap_or_default();
        match latm::scan_loas(rest, *synced, end) {
            Scan::Frame { skipped, frame } => {
                let bytes = rest.get(skipped..skipped + frame.len).unwrap_or_default();
                if let Some(pts) = stamps.at(at + skipped) {
                    sink.state(pts);
                }
                flow = frames.packet(bytes, sink, tally)?;
                at += skipped + frame.len;
                *synced = true;
            }
            Scan::More { skipped } => {
                at += skipped;
                *synced &= skipped == 0;
                break;
            }
        }
    }
    let read = at.min(data.len());
    data.drain(..read);
    stamps.drop(read);
    Ok(flow)
}

/// The config of the LATM stream with packet ID `pid`, read a PES packet at a time, within its
/// first MiB: the first one a later element repeats, as [`latm::stream_config`] chooses it, or
/// else the first found that a decoder can be made from.
fn first_config<S: Source + ?Sized>(
    source: &S,
    ts: &TransportStream,
    pid: u16,
    limits: &Limits,
) -> Result<Option<StreamMuxConfig>, Error> {
    let mut held: Vec<u8> = Vec::new();
    let mut seen: Vec<StreamMuxConfig> = Vec::new();
    let mut elements: Vec<Vec<u8>> = Vec::new();
    let (mut chosen, mut read, mut synced) = (None, 0usize, true);
    pieria_ts::each_payload(source, ts, pid, limits, |p| {
        read = read.saturating_add(p.data.len());
        held.extend_from_slice(&p.data);
        let mut at = 0;
        while chosen.is_none() {
            match latm::scan_loas(held.get(at..).unwrap_or_default(), synced, false) {
                Scan::Frame { skipped, frame } => {
                    if let Some(config) = latm::element_config(frame.element) {
                        if seen.contains(&config) {
                            chosen = Some(config);
                        } else if seen.len() < 8 {
                            seen.push(config);
                            elements.push(frame.element.to_vec());
                        }
                    }
                    at += skipped + frame.len;
                    synced = true;
                }
                Scan::More { skipped } => {
                    at += skipped;
                    synced &= skipped == 0;
                    break;
                }
            }
        }
        held.drain(..at.min(held.len()));
        let done = chosen.is_some() || read > CONFIG_SEARCH;
        Ok(if done {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        })
    })?;
    // Without one repeated, the first whose own element's frame decodes with it, as ffmpeg
    // decodes behind it where the first is damaged; else the first a decoder can be made from.
    let decodes = seen
        .iter()
        .zip(&elements)
        .find(|(_, element)| decodes_alone(element))
        .map(|(c, _)| *c);
    let usable = seen
        .iter()
        .find(|c| pieria_aac::Decoder::from_config(&c.audio).is_ok());
    Ok(chosen
        .or(decodes)
        .or(usable.copied())
        .or(seen.first().copied()))
}

/// Whether the frame of `element`, an element carrying its config, decodes with that config.
fn decodes_alone(element: &[u8]) -> bool {
    let mut demuxer = Demuxer::default();
    let Ok(payload) = demuxer.element(element, true) else {
        return false;
    };
    pieria_aac::Decoder::from_config(&payload.config.audio)
        .is_ok_and(|mut decoder| decoder.decode(demuxer.payload()).is_ok())
}
