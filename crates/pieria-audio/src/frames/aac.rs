//! A stream's AAC frames: raw, in ADTS or in LATM.

use pieria_core::Error;
use pieria_headers::latm::StreamMuxConfig;
use pieria_pcm::Audio;

use super::{Frames, Sent};
use crate::latm::Latm;
use crate::sink::Sink;
use crate::speakers;

/// An AAC stream's decoder, once made, whether its frames are ADTS, its LATM elements if it's
/// in LATM, and the speakers of its channels.
pub(crate) struct AacFrames {
    decoder: Option<pieria_aac::Decoder>,
    pub(crate) adts: bool,
    /// Whether a packet may hold several raw frames.
    several: bool,
    latm: Option<Latm>,
    speakers: Vec<u32>,
}

impl AacFrames {
    /// Whether `data`, of a stream of raw frames, is one.
    pub(super) fn holds_one(&mut self, data: &[u8]) -> bool {
        let decoder = self.decoder.as_mut();
        decoder.is_some_and(|d| d.decode(data).is_ok() && raw_taken(d, data) == data.len())
    }
}

impl Frames {
    /// A decoder of ADTS frames, made from the first frame's header.
    pub(crate) fn adts() -> Self {
        Self::Aac(Box::new(AacFrames {
            decoder: None,
            adts: true,
            several: false,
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
            several: false,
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
            several: false,
            latm: None,
        })))
    }

    /// Takes a packet for as many raw AAC frames as it holds, one after another. Only an AVI
    /// file's writer is known to put several in one.
    pub(crate) fn several_to_a_packet(&mut self) {
        if let Self::Aac(frames) = self {
            frames.several = true;
        }
    }
}

/// The bytes of `data` the raw AAC frame just decoded took, with padding after it.
fn raw_taken(decoder: &pieria_aac::Decoder, data: &[u8]) -> usize {
    let taken = decoder.taken();
    let rest = data.get(taken..).unwrap_or_default();
    // No frame is shorter: a channel's element alone takes more.
    let padding = rest.len() < 4 || rest.iter().all(|&b| b == 0);
    if padding { data.len() } else { taken }
}

/// Decodes an AAC frame, making the decoder from the first ADTS header or LATM config, and
/// sends it on.
pub(super) fn aac(
    frames: &mut AacFrames,
    data: &[u8],
    sink: &mut Sink<'_, '_>,
) -> Result<Sent, Error> {
    let AacFrames {
        decoder,
        adts,
        several,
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
        let own = made.decode(data).map(|_| ());
        own.map(|()| match taken {
            Some(taken) => taken,
            None if *several => raw_taken(made, data),
            None => data.len(),
        })
    };
    let failed = match decoded {
        Ok(used) => {
            if let Some(latm) = latm {
                latm.decoded();
            }
            let block = made.block();
            speakers::aac_decoded(made, block.channels, speakers);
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
