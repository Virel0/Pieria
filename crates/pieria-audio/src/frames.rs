//! Decoding a stream's frames, whether a container hands them out a packet at a time or a raw
//! stream or transport stream runs them together, and sending each block on.

use std::ops::ControlFlow;

use pieria_core::{Error, Limits};
use pieria_headers::latm::StreamMuxConfig;
use pieria_headers::opus::OpusConfig;
use pieria_pcm::Audio;
use pieria_pcm::tracks::BluRayDecoder;

use crate::latm::Latm;
use crate::sink::Sink;
use crate::speakers;

/// The most bytes a raw stream keeps ahead of the frame being decoded: more than an E-AC-3
/// frame with its dependent substreams, or a DTS core frame with a DTS-HD substream, can take.
pub(crate) const AHEAD: usize = 64 * 1024;

/// One stream's decoder, and the speakers of its channels.
pub(crate) enum Frames {
    /// FLAC frames, each a whole block.
    Flac(pieria_flac::FrameDecoder, Vec<u32>),
    /// Interleaved PCM, any number of whole sample frames at a time.
    Pcm(pieria_pcm::Decoder, Vec<u32>),
    /// Blu-ray LPCM packets, and the speakers of the channel code last seen.
    BluRay(BluRayDecoder, Option<(u8, Vec<u32>)>),
    /// AC-3 and E-AC-3 sync frames, and the speakers of the channels last decoded.
    Ac3(Box<pieria_ac3::Decoder>, Option<(u16, Vec<u32>)>),
    /// DTS core frames, likewise.
    Dts(Box<pieria_dts::Decoder>, Option<(u16, Vec<u32>)>),
    /// Vorbis packets, each overlapped with the one before.
    Vorbis(Box<pieria_vorbis::Decoder>, Vec<u32>),
    /// Opus packets, each holding a packet of every stream of the track, at 48 kHz.
    Opus(Box<pieria_opus::StreamDecoder>, Vec<u32>),
    /// MPEG audio frames of any layer (MP3's with the bit reservoir and overlap between them),
    /// and the speakers of the channels last decoded.
    Mp3(Box<pieria_mp3::Decoder>, Vec<u32>),
    /// AAC frames, each overlapped with the one before: raw ones from MP4 or Matroska, whose
    /// decoder the setup data made, or ADTS frames, whose decoder their first header makes.
    Aac(Box<AacFrames>),
    /// ALAC frames, each whole in a packet.
    Alac(Box<pieria_alac::Decoder>, Vec<u32>),
    /// WavPack blocks from Matroska, a frame's to a packet, the format version the track's
    /// setup gives, and the speakers of the channel mask last seen.
    WavPack(Box<pieria_wavpack::Decoder>, u16, Option<(u32, Vec<u32>)>),
}

/// An AAC stream's decoder, once made, whether its frames are ADTS, its LATM elements if it's
/// in LATM, and the speakers of its channels.
pub(crate) struct AacFrames {
    decoder: Option<pieria_aac::Decoder>,
    adts: bool,
    latm: Option<Latm>,
    speakers: Vec<u32>,
}

/// What sending a decoded frame on gave: whether to go on and the bytes the frame took, or the
/// caller's error.
pub(crate) type Sent = Result<(ControlFlow<()>, usize), Error>;

/// How decoding went: frames decoded, and the first error of a frame that didn't decode.
#[derive(Debug, Default)]
pub(crate) struct Tally {
    pub(crate) decoded: u64,
    pub(crate) first_error: Option<Error>,
}

impl Tally {
    /// The error to give for a stream in which no frame decoded, if any frame failed.
    pub(crate) fn verdict(self) -> Result<(), Error> {
        match self.first_error {
            Some(e) if self.decoded == 0 => Err(e),
            _ => Ok(()),
        }
    }

    fn failed(&mut self, e: Error) -> Result<(), Error> {
        // Past the limits is never a damaged frame to step over.
        if matches!(e, Error::TooLarge { .. } | Error::Read { .. }) {
            return Err(e);
        }
        self.first_error.get_or_insert(e);
        Ok(())
    }
}

impl Frames {
    /// An AC-3 or E-AC-3 decoder with the options ffmpeg's decoder uses by default.
    pub(crate) fn ac3() -> Self {
        Self::Ac3(Box::default(), None)
    }

    /// A DTS core decoder, likewise.
    pub(crate) fn dts() -> Self {
        Self::Dts(Box::default(), None)
    }

    /// An MPEG audio decoder, for layers I, II and III.
    pub(crate) fn mp3() -> Self {
        Self::Mp3(Box::default(), Vec::new())
    }

    /// A decoder of ADTS frames, made from the first frame's header.
    pub(crate) fn adts() -> Self {
        Self::Aac(Box::new(AacFrames {
            decoder: None,
            adts: true,
            latm: None,
            speakers: Vec::new(),
        }))
    }

    /// A decoder of AAC in LOAS frames, made from the first config: `config`, given ahead of
    /// the frames, or the first they carry.
    pub(crate) fn latm(config: Option<StreamMuxConfig>) -> Self {
        Self::Aac(Box::new(AacFrames {
            decoder: None,
            adts: false,
            latm: Some(Latm::new(config)),
            speakers: Vec::new(),
        }))
    }

    /// A decoder of raw AAC frames, for the stream the AudioSpecificConfig `config` describes,
    /// laid out by the program configuration it carries, if any.
    pub(crate) fn aac(config: &[u8]) -> Result<Self, Error> {
        let decoder = pieria_aac::Decoder::from_audio_specific_config(config)?;
        Ok(Self::Aac(Box::new(AacFrames {
            speakers: Vec::new(),
            decoder: Some(decoder),
            adts: false,
            latm: None,
        })))
    }

    /// A decoder of the Opus track `config` describes, which leaves its pre-skip to the
    /// container's trim: containers say where the audio starts in their own ways.
    pub(crate) fn opus(config: &OpusConfig) -> Result<Self, Error> {
        let decoder = pieria_opus::StreamDecoder::new(&OpusConfig {
            pre_skip: 0,
            ..config.clone()
        })?;
        let order = speakers::opus(config.mapping_family, config.channels);
        Ok(Self::Opus(Box::new(decoder), order))
    }

    /// A decoder of ALAC frames, for the stream the cookie `config` describes.
    pub(crate) fn alac(config: pieria_alac::Config, limits: &Limits) -> Self {
        let order = speakers::alac(&config);
        Self::Alac(Box::new(pieria_alac::Decoder::new(config, *limits)), order)
    }

    /// A decoder of WavPack blocks from Matroska, whose codec private data holds the format
    /// version (observed: ffmpeg writes 0x410 there).
    pub(crate) fn wavpack(private: &[u8], limits: &Limits) -> Self {
        let version = match private {
            [a, b, ..] => u16::from_le_bytes([*a, *b]),
            _ => 0x410,
        };
        Self::WavPack(
            Box::new(pieria_wavpack::Decoder::new(*limits)),
            version,
            None,
        )
    }

    /// Decodes the frames one container packet holds and sends them on. A frame that doesn't
    /// decode is stepped over with the rest of its packet, as a damaged packet is, and counted;
    /// one that uses what Pieria doesn't decode stops the stream.
    pub(crate) fn packet(
        &mut self,
        mut data: &[u8],
        sink: &mut Sink<'_, '_>,
        tally: &mut Tally,
    ) -> Result<ControlFlow<()>, Error> {
        while !data.is_empty() {
            match self.decode(data, sink) {
                Ok(sent) => {
                    let (flow, used) = sent?;
                    tally.decoded += 1;
                    if flow.is_break() {
                        return Ok(flow);
                    }
                    data = data.get(used.max(1)..).unwrap_or_default();
                }
                Err(e @ Error::Unsupported { .. }) => return Err(e),
                Err(e) => {
                    tally.failed(e)?;
                    break;
                }
            }
        }
        Ok(ControlFlow::Continue(()))
    }

    /// Decodes the frame `data` starts with, sends it on, and says how many bytes it took. The
    /// outer error is the frame's, the inner one the caller's, which ends the stream.
    pub(crate) fn decode(&mut self, data: &[u8], sink: &mut Sink<'_, '_>) -> Result<Sent, Error> {
        match self {
            Self::Flac(decoder, speakers) => {
                let (block, used) = decoder.decode(data)?;
                // A frame's own header gives its channels; a stream's are fixed by its
                // STREAMINFO, which the speakers come from. A frame that differs is damaged.
                if usize::from(block.channels) != speakers.len() {
                    return Err(Error::Invalid {
                        at: 0,
                        what: "a FLAC frame whose channels differ from its stream's",
                    });
                }
                Ok(sink
                    .send(&Audio::Int(block), speakers)
                    .map(|flow| (flow, used)))
            }
            Self::Pcm(decoder, speakers) => {
                let audio = decoder.decode(data)?;
                Ok(sink.send(&audio, speakers).map(|flow| (flow, data.len())))
            }
            Self::BluRay(decoder, layout) => blu_ray(decoder, layout, data, sink),
            Self::Ac3(decoder, layout) => {
                let (frame, used) = decoder.decode(data)?;
                let order = cached(layout, frame.locations);
                Ok(sink
                    .send(&Audio::Float(frame.audio), order)
                    .map(|flow| (flow, used)))
            }
            Self::Dts(decoder, layout) => {
                let (frame, used) = decoder.decode(data)?;
                // ffmpeg decodes these too, to more channels, a higher rate or lossless audio,
                // so the core alone wouldn't be the same audio.
                if frame.substream || frame.core.extension.is_some() {
                    return Err(Error::Unsupported {
                        at: 0,
                        what: "DTS with extensions to its core",
                    });
                }
                let order = cached(layout, frame.locations);
                Ok(sink
                    .send(&Audio::Float(frame.audio), order)
                    .map(|flow| (flow, used)))
            }
            Self::Mp3(decoder, speakers) => {
                let (block, used) = decoder.decode(data)?;
                if speakers.len() != usize::from(block.channels) {
                    *speakers = speakers::xiph(block.channels);
                }
                Ok(sink
                    .send(&Audio::Float(block), speakers)
                    .map(|flow| (flow, used)))
            }
            Self::Vorbis(decoder, speakers) => {
                let block = decoder.decode(data)?;
                // The first packet only primes the overlap.
                if block.len == 0 {
                    return Ok(Ok((ControlFlow::Continue(()), data.len())));
                }
                Ok(sink
                    .send(&Audio::Float(block), speakers)
                    .map(|flow| (flow, data.len())))
            }
            Self::Opus(decoder, speakers) => opus(decoder, speakers, data, sink),
            Self::Aac(frames) => aac(frames, data, sink),
            Self::WavPack(decoder, version, layout) => {
                let mut sent = Ok(ControlFlow::Continue(()));
                for block in pieria_wavpack::matroska_blocks(data, *version) {
                    let (header, body) = block?;
                    if let Some(frame) = decoder.block(&header, body)? {
                        let (audio, order) = wavpack_audio(&frame, layout);
                        sent = sink.send(&audio, order);
                    }
                }
                Ok(sent.map(|flow| (flow, data.len())))
            }
            Self::Alac(decoder, speakers) => {
                let block = decoder.decode(data)?;
                Ok(sink
                    .send(&Audio::Int(block), speakers)
                    .map(|flow| (flow, data.len())))
            }
        }
    }
}

/// Decodes an AAC frame, making the decoder from the first ADTS header or LATM config, and
/// sends it on.
fn aac(frames: &mut AacFrames, data: &[u8], sink: &mut Sink<'_, '_>) -> Result<Sent, Error> {
    let AacFrames {
        decoder,
        adts,
        latm,
        speakers,
    } = frames;
    let (data, taken) = match latm {
        Some(latm) => {
            let (payload, taken, made) = latm.frame(data, decoder)?;
            if let (true, Some(d)) = (made, decoder.as_ref()) {
                *speakers = speakers::aac(d.configuration()).to_vec();
            }
            (payload, Some(taken))
        }
        None => (data, None),
    };
    let made = match decoder {
        Some(d) => d,
        None => decoder.insert(pieria_aac::Decoder::from_adts(
            &pieria_headers::aac::parse_adts(data)?,
        )?),
    };
    let decoded = if *adts {
        made.decode_adts(data).map(|(_, used)| used)
    } else {
        made.decode(data).map(|_| taken.unwrap_or(data.len()))
    };
    let failed = match decoded {
        Ok(used) => {
            if let Some(latm) = latm {
                latm.decoded();
            }
            let block = made.block();
            aac_speakers(made, block.channels, speakers);
            return Ok(sink
                .send(&Audio::Float(block), speakers)
                .map(|flow| (flow, used)));
        }
        Err(e) => e,
    };
    // The decoder refusing the whole stream, as SBR with more than two channels found at the
    // first frame, ends it, raw or not: stepping over would make it shorter instead.
    if made.refusal().is_some() {
        return Ok(Err(failed));
    }
    if let Some(latm) = latm {
        latm.failed(decoder);
    }
    // In LATM, whose frames a transport stream's damage can't be told from by their framing, a
    // frame that reads as using what isn't decoded is damage, stepped over like any other.
    match failed {
        Error::Unsupported { what, .. } if taken.is_some() => Err(Error::Invalid { at: 0, what }),
        failed => Err(failed),
    }
}

/// Sets `speakers` to those of the `channels` channels the AAC decoder's last frame gave, when
/// they changed: a program configuration's, or the channel configuration's, where HE-AAC
/// decodes a mono core to two channels, the same: they're the front pair.
fn aac_speakers(decoder: &pieria_aac::Decoder, channels: u8, out: &mut Vec<u32>) {
    if let Some(program) = decoder.program() {
        let wanted = speakers::aac_program(program.speakers());
        if !out.iter().copied().eq(wanted.clone()) {
            out.clear();
            out.extend(wanted);
        }
        return;
    }
    let order = match (decoder.configuration(), channels) {
        (1, 2) => speakers::aac(2),
        (c, n) => Some(speakers::aac(c))
            .filter(|o| o.len() == usize::from(n))
            .unwrap_or(&[]),
    };
    if order.is_empty() {
        if out.len() != usize::from(channels) || out.iter().any(|&s| s != 0) {
            *out = speakers::unknown(channels);
        }
    } else if out.as_slice() != order {
        *out = order.to_vec();
    }
}

/// Decodes a Blu-ray LPCM packet and sends it on, with the speakers of its channel code, worked
/// out again only when the code changes.
fn blu_ray(
    decoder: &mut BluRayDecoder,
    layout: &mut Option<(u8, Vec<u32>)>,
    data: &[u8],
    sink: &mut Sink<'_, '_>,
) -> Result<Sent, Error> {
    let header = pieria_headers::lpcm_bluray::parse_header(data)?;
    let code = header.channel_code;
    if layout.as_ref().is_none_or(|(c, _)| *c != code) {
        let order = speakers::blu_ray(code).ok_or(Error::Unsupported {
            at: 0,
            what: "Blu-ray LPCM 7.1, whose channel order wasn't observed",
        })?;
        *layout = Some((code, order));
    }
    let block = decoder.decode(data)?;
    let order = layout
        .as_ref()
        .map(|(_, o)| o.as_slice())
        .unwrap_or_default();
    Ok(sink
        .send(&Audio::Int(block), order)
        .map(|flow| (flow, data.len())))
}

/// Decodes an Opus packet, a packet of every stream of the track, and sends it on.
fn opus(
    decoder: &mut pieria_opus::StreamDecoder,
    speakers: &[u32],
    data: &[u8],
    sink: &mut Sink<'_, '_>,
) -> Result<Sent, Error> {
    let block = decoder.decode(data)?;
    Ok(sink
        .send(&Audio::Float(block), speakers)
        .map(|flow| (flow, data.len())))
}

/// A WavPack frame as audio, and the speakers of its channels from its mask, worked out again
/// only when the mask changes.
pub(crate) fn wavpack_audio<'a, 'b>(
    frame: &pieria_wavpack::Frame<'a>,
    layout: &'b mut Option<(u32, Vec<u32>)>,
) -> (Audio<'a>, &'b [u32]) {
    let (audio, channels) = match frame.samples {
        pieria_wavpack::Samples::Int(b) => (Audio::Int(b), b.channels),
        pieria_wavpack::Samples::Float(b) => (Audio::Float(b), b.channels),
    };
    let stale = layout
        .as_ref()
        .is_none_or(|(m, o)| *m != frame.mask || o.len() != usize::from(channels));
    if stale {
        *layout = Some((frame.mask, speakers::wavpack(frame.mask, channels)));
    }
    let order = layout
        .as_ref()
        .map(|(_, o)| o.as_slice())
        .unwrap_or_default();
    (audio, order)
}

/// The speakers of `locations`, worked out again only when they change.
fn cached(layout: &mut Option<(u16, Vec<u32>)>, locations: u16) -> &[u32] {
    if layout.as_ref().is_none_or(|(l, _)| *l != locations) {
        *layout = Some((locations, speakers::from_locations(locations)));
    }
    layout
        .as_ref()
        .map(|(_, o)| o.as_slice())
        .unwrap_or_default()
}

/// A raw AC-3, E-AC-3 or DTS stream, as a file or a transport stream's packets run its frames
/// together: bytes come in, and frames are decoded as soon as enough follow them. Where no frame
/// decodes, the bytes are stepped over one at a time until one does, as after damage.
#[derive(Debug, Default)]
pub(crate) struct ByteStream {
    data: Vec<u8>,
    at: usize,
}

impl ByteStream {
    /// Takes `bytes` in, within `limits`.
    pub(crate) fn push(&mut self, bytes: &[u8], limits: &Limits) -> Result<(), Error> {
        if self.at > 0 {
            self.data.drain(..self.at);
            self.at = 0;
        }
        let held = self.data.len().saturating_add(bytes.len());
        limits.allocation(held as u64, 0)?;
        self.data.extend_from_slice(bytes);
        Ok(())
    }

    /// Decodes and sends on every frame with at least [`AHEAD`] bytes after its start, or, at
    /// the stream's `end`, every frame there is.
    pub(crate) fn drain(
        &mut self,
        frames: &mut Frames,
        sink: &mut Sink<'_, '_>,
        tally: &mut Tally,
        end: bool,
    ) -> Result<ControlFlow<()>, Error> {
        loop {
            let rest = self.data.get(self.at..).unwrap_or_default();
            if rest.is_empty() || (!end && rest.len() < AHEAD) {
                return Ok(ControlFlow::Continue(()));
            }
            match frames.decode(rest, sink) {
                Ok(sent) => {
                    let (flow, used) = sent?;
                    tally.decoded += 1;
                    self.at += used.clamp(1, rest.len());
                    if flow.is_break() {
                        return Ok(flow);
                    }
                }
                Err(Error::Truncated { .. }) if end => return Ok(ControlFlow::Continue(())),
                Err(e) => {
                    tally.failed(e)?;
                    self.at += 1;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
