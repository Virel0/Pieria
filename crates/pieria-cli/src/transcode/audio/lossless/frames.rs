//! Encoding one frame at a time, so that several threads can share a stream's.

use pieria_alac as alac;
use pieria_core::audio::Block;
use pieria_core::{Error, Limits};
use pieria_flac as flac;
use pieria_fmp4::{AudioCodec, setup};

use super::{AudioFrame, Become, FRAME};
use crate::convert::samples::Shape;

/// A frame's samples on their way to be encoded.
pub(super) struct Samples {
    pub(super) codec: Become,
    pub(super) shape: Shape,
    /// The frame's number on the full run's grid.
    pub(super) number: u64,
    /// When it's shown, in samples.
    pub(super) shown: i64,
    /// Planar: channel `c`'s from `c × len`.
    pub(super) planar: Vec<i32>,
    /// Samples a channel, [`FRAME`] in all but the last.
    pub(super) len: usize,
}

/// Encodes `samples` as one frame. `encoder` is the thread's own, kept from frame to frame.
pub(super) fn encode_frame(
    encoder: &mut Option<Encoder>,
    samples: Samples,
) -> Result<AudioFrame, Error> {
    let made = match encoder.take() {
        Some(made) => made,
        None => Encoder::new(samples.codec, &samples.shape)?,
    };
    let block = Block {
        sample_rate: samples.shape.sample_rate,
        bits_per_sample: samples.shape.depth,
        channels: samples.shape.channels,
        len: samples.len,
        samples: &samples.planar,
    };
    let mut data = Vec::new();
    let number = u32::try_from(samples.number).unwrap_or(u32::MAX);
    match made {
        Encoder::Flac(e) => {
            let mut e = e.numbered_from(number);
            e.push(&block, |f| {
                data.extend_from_slice(f.data);
                Ok(())
            })?;
            if data.is_empty() {
                // Less than a whole frame: the stream's last.
                e.finish(|f| {
                    data.extend_from_slice(f.data);
                    Ok(())
                })?;
            } else {
                *encoder = Some(Encoder::Flac(Box::new(e)));
            }
        }
        Encoder::Alac(mut e) => {
            e.push(&block, |f| {
                data.extend_from_slice(f.data);
                Ok(())
            })?;
            if data.is_empty() {
                e.finish(|f| {
                    data.extend_from_slice(f.data);
                    Ok(())
                })?;
            } else {
                *encoder = Some(Encoder::Alac(e));
            }
        }
    }
    Ok(AudioFrame {
        samples: samples.shown,
        placed: samples.shown,
        lasts: i64::try_from(samples.len).unwrap_or(i64::MAX),
        data,
    })
}

/// An encoder of either codec.
pub(super) enum Encoder {
    Flac(Box<flac::Encoder>),
    Alac(Box<alac::Encoder>),
}

impl Encoder {
    /// An encoder of `codec` for blocks of `shape`.
    pub(super) fn new(codec: Become, shape: &Shape) -> Result<Self, Error> {
        let limits = Limits::default();
        let (rate, channels, depth) = (shape.sample_rate, shape.channels, shape.depth);
        if codec == Become::Alac {
            let settings = alac::Settings::new(rate, channels, depth);
            return Ok(Self::Alac(Box::new(alac::Encoder::new(settings, &limits)?)));
        }
        let mut settings = flac::Settings::new(rate, channels, depth);
        settings.block_size = FRAME as u16;
        Ok(Self::Flac(Box::new(flac::Encoder::new(settings, &limits)?)))
    }

    /// How MP4 describes its stream.
    pub(super) fn described(&self) -> Result<AudioCodec, Error> {
        Ok(match self {
            Self::Flac(e) => {
                let private = flac::codec_private(&e.stream_info());
                let dfla = setup::dfla(&private)?;
                AudioCodec::Flac { dfla }
            }
            Self::Alac(e) => AudioCodec::Alac {
                config: e.config().atom().to_vec(),
            },
        })
    }
}
