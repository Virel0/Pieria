//! A DTS stream's frames: the core, or a DTS-HD substream's lossless audio where it has some.

use pieria_core::Error;
use pieria_pcm::Audio;

use super::{Sent, cached};
use crate::sink::Sink;

/// A DTS stream's decoders, and the speakers of the channels last decoded.
#[derive(Default)]
pub(crate) struct DtsFrames {
    core: pieria_dts::Decoder,
    /// The core in the fixed-point arithmetic lossless channels over it were coded against.
    fixed: pieria_dts::FixedDecoder,
    /// Whether a frame of the stream had lossless audio.
    lossless_seen: bool,
    lossless: pieria_dts::Lossless,
    /// The core's channels as `pieria_headers::ac3::location` bits, and their speakers.
    layout: Option<(u16, Vec<u32>)>,
    /// The lossless asset's `bOne2OneMapChannels2Speakers`, as the last static fields said.
    one_to_one: Option<bool>,
    /// The lossless channels' speaker bits, and their speakers in order.
    speakers: (u32, Vec<u32>),
    /// Whether the last frame's lossless audio was refused after its headers' CRCs passed: a
    /// form this decoder doesn't decode, which ends the stream rather than leave a gap.
    pub(super) refused: bool,
}

/// Decodes a DTS frame: its DTS-HD substream's lossless audio, where it has some, as the
/// integers ffmpeg gives, else the core alone. Lossless channels coded over the core take it as
/// `pieria_dts::FixedDecoder` decodes it. A frame with extensions to its core other than
/// lossless audio is refused, as ffmpeg decodes it to other audio; so is lossless audio this
/// decoder doesn't decode (`pieria_dts::Lossless`), and lossless channels over a core the
/// fixed-point decoder doesn't decode.
pub(super) fn dts(
    frames: &mut DtsFrames,
    data: &[u8],
    sink: &mut Sink<'_, '_>,
) -> Result<Sent, Error> {
    frames.refused = false;
    let found = pieria_dts::lossless_data(data);
    // Once the stream has shown lossless audio, its core is decoded in fixed point in every
    // frame that has one, lossless data damaged or not, as the core's prediction and filter
    // banks carry on from frame to frame.
    frames.lossless_seen |= matches!(found, Ok(Some(_)));
    let sync = data.first_chunk::<4>().map(|s| u32::from_be_bytes(*s));
    let fixed = (frames.lossless_seen && sync == Some(pieria_headers::dts::CORE_SYNC))
        .then(|| frames.fixed.decode(data));
    let found = match found {
        Err(e @ Error::Unsupported { .. }) => {
            frames.refused = true;
            return Err(e);
        }
        found => found?,
    };
    if let Some(found) = found {
        frames.one_to_one = found.one_to_one.or(frames.one_to_one);
        // A core the fixed-point decoder doesn't decode is left out, so that lossless audio
        // needing it is refused.
        let core = match fixed {
            Some(Ok(f)) => Some(pieria_dts::Core {
                mask: f.speakers,
                len: f.len,
                samples: f.samples,
            }),
            Some(Err(Error::Unsupported { .. })) | None => None,
            Some(Err(e)) => return Err(e),
        };
        let decoded = match frames.one_to_one {
            Some(one_to_one) => frames.lossless.decode(found.xll, one_to_one, core),
            None => Err(Error::Unsupported {
                at: 0,
                what: "DTS-HD lossless audio before the substream's static fields",
            }),
        };
        let frame = match decoded {
            Err(e @ Error::Unsupported { .. }) => {
                frames.refused = true;
                return Err(e);
            }
            frame => frame?,
        };
        if frames.speakers.0 != frame.speakers || frames.speakers.1.is_empty() {
            let bits = (0..32).map(|b| 1u32 << b);
            frames.speakers = (
                frame.speakers,
                bits.filter(|b| frame.speakers & b != 0).collect(),
            );
        }
        return Ok(sink
            .send(&Audio::Int(frame.audio), &frames.speakers.1)
            .map(|flow| (flow, found.size)));
    }
    let (frame, used) = frames.core.decode(data)?;
    // ffmpeg decodes these too, to more channels, a higher rate or lossless audio, so the core
    // alone wouldn't be the same audio.
    if frame.substream || frame.core.extension.is_some() {
        return Err(Error::Unsupported {
            at: 0,
            what: "DTS with extensions to its core",
        });
    }
    let order = cached(&mut frames.layout, frame.locations);
    Ok(sink
        .send(&Audio::Float(frame.audio), order)
        .map(|flow| (flow, used)))
}
