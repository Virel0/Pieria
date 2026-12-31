//! The processor's encoders, `pieria-h264enc`, `pieria-hevcenc` and `pieria-av1enc` ([`av1`]), as
//! one: their settings from what's asked for, pictures in, coded pictures out.

use pieria_core::{Error, Limits, Threads};
use pieria_gpu::encode::RateControl;
use pieria_h264enc as h264;
use pieria_hevcenc as h265;

use super::av1;
use crate::Failure;
use crate::transcode::encode::Decoded;
use crate::transcode::encoders::{Choice, LIVE, Shape, VideoCodec, Wanted, rate_control};

/// The most B pictures in a row, and how many pictures a decoder then holds back at most to show
/// them in order: the middle one of three is coded before the two beside it.
const BETWEEN: u8 = 3;
const REORDERED: usize = 2;

/// Whether the processor encodes `codec` at `depth` bits.
pub(crate) fn encodes(codec: VideoCodec, depth: u8) -> bool {
    matches!(
        (codec, depth),
        (VideoCodec::H264, 8) | (VideoCodec::H265 | VideoCodec::Av1, 8 | 10)
    )
}

/// An encoder's settings.
#[derive(Debug, Clone, Copy)]
pub(super) enum Settings {
    H264(h264::Settings, h264::Signal),
    H265(h265::Settings, h265::Speed, h265::Described),
    Av1(av1::Settings),
}

/// A picture encoded: its access unit, its place among those given, and whether it's a key picture.
pub(super) struct Coded {
    pub(super) data: Vec<u8>,
    pub(super) number: u64,
    pub(super) key: bool,
}

/// An encoder at work.
pub(super) trait Codes {
    /// Takes `picture`, of the encoder's shape and not lent on a GPU, to be a `key` picture or not.
    /// Gives a buffer for another, if one of its own isn't needed any more.
    fn push(&mut self, picture: Decoded, key: bool) -> Result<Option<Vec<u8>>, Error>;
    /// Whether the last picture given is a key picture, asked for or not; `false` where the encoder
    /// doesn't say.
    fn keyed(&self) -> bool {
        false
    }
    /// The next picture coded, if one is ready.
    fn take(&mut self) -> Option<Coded>;
    /// Codes the pictures that wait, as no more follow.
    fn finish(&mut self) -> Result<(), Error>;
}

impl Codes for h264::Encoder<'_> {
    fn push(&mut self, picture: Decoded, key: bool) -> Result<Option<Vec<u8>>, Error> {
        match picture.shared {
            Some(shared) => self.push_shared(shared, key).map(|()| None),
            None => self.push_owned(picture.data, picture.chroma, key).map(Some),
        }
    }

    fn take(&mut self) -> Option<Coded> {
        let coded = self.take()?;
        Some(Coded {
            data: coded.data,
            number: coded.number,
            key: coded.key,
        })
    }

    fn finish(&mut self) -> Result<(), Error> {
        self.finish()
    }
}

impl Codes for h265::Encoder<'_> {
    fn push(&mut self, picture: Decoded, key: bool) -> Result<Option<Vec<u8>>, Error> {
        if let Some(shared) = picture.shared {
            self.push_shared(shared.as_ref(), key)?;
            return Ok(None);
        }
        self.push_packed(&picture.data, picture.chroma, key)?;
        Ok(Some(picture.data))
    }

    fn keyed(&self) -> bool {
        self.key()
    }

    fn take(&mut self) -> Option<Coded> {
        let coded = self.take()?;
        Some(Coded {
            data: coded.data,
            number: coded.number,
            key: coded.key,
        })
    }

    fn finish(&mut self) -> Result<(), Error> {
        self.finish()
    }
}

/// How finely pictures are to be coded, for any of the encoders.
pub(super) enum Rate {
    Quantiser(u8),
    /// The rate to come to, its cap and the buffer.
    Bits([u64; 3]),
}

impl Rate {
    /// A bit rate's cap and buffer are as the GPU encoders are given them: the rate itself for CBR
    /// and twice it for VBR, and two seconds of the rate.
    fn of(asked: RateControl) -> Self {
        let bits = |target: u64, times| {
            let [most, buffer] = [times, 2].map(|times| target.saturating_mul(times));
            Self::Bits([target, most, buffer])
        };
        match asked {
            RateControl::ConstantQp(qp) => Self::Quantiser(qp),
            RateControl::Cbr(rate) => bits(rate, 1),
            RateControl::Vbr(rate) => bits(rate, 2),
        }
    }
}

impl Settings {
    /// The settings for pictures of `shape` coded as `wanted` says.
    pub(super) fn new(wanted: &Wanted, shape: &Shape) -> Result<Self, Failure> {
        if !encodes(wanted.codec, shape.depth) {
            let why = "the processor encodes H.264 at 8 bits, and H.265 and AV1 at 8 or 10";
            return Err(Failure::new(4, why));
        }
        let [width, height] = shape.size;
        let frame_rate = shape.frame_rate.into();
        let rate = Rate::of(rate_control(wanted, shape));
        if wanted.codec == VideoCodec::Av1 {
            return av1::Settings::new(shape, &rate).map(Self::Av1);
        }
        if wanted.codec == VideoCodec::H265 {
            let settings = h265::Settings {
                width,
                height,
                bit_depth: shape.depth,
                frame_rate,
                rate: match (wanted.quality, rate) {
                    (Some(quality), _) => h265::Rate::Quality { quality, cap: None },
                    (None, Rate::Quantiser(qp)) => h265::Rate::Quantiser(qp),
                    (None, Rate::Bits([target, most, buffer])) => h265::Rate::Bits {
                        target,
                        most,
                        buffer,
                    },
                },
                between: BETWEEN,
                reconstruction: false,
                sample_aspect_ratio: shape.aspect,
            };
            let speed = if wanted.choice == Choice::Cpu && wanted.quality_level == LIVE {
                h265::Speed::Live
            } else {
                h265::Speed::Usual
            };
            return Ok(Self::H265(settings, speed, h265::Described::default()));
        }
        let settings = h264::Settings {
            width,
            height,
            frame_rate,
            rate: match rate {
                Rate::Quantiser(qp) => h264::Rate::Quantiser(qp),
                Rate::Bits([target, most, buffer]) => h264::Rate::Bits {
                    target,
                    most,
                    buffer,
                },
            },
            between: BETWEEN,
            reconstruction: false,
            sample_aspect_ratio: shape.aspect,
        };
        Ok(Self::H264(settings, h264::Signal::default()))
    }

    /// Has the stream say `described` of its pictures, H.264's their colours alone: at 8 bits it
    /// has no HDR10 to describe.
    pub(super) fn describe(&mut self, described: h265::Described) {
        match self {
            Self::H264(_, said) => {
                *said = h264::Signal {
                    colour: described.colour,
                    full_range: described.full_range,
                    siting: described.siting,
                }
            }
            Self::H265(.., said) => *said = described,
            Self::Av1(settings) => settings.describe(described),
        }
    }

    /// The codec's name.
    pub(super) fn name(&self) -> &'static str {
        match self {
            Self::H264(..) => "H.264",
            Self::H265(..) => "H.265",
            Self::Av1(_) => "AV1",
        }
    }

    /// How many pictures a decoder holds back at most to show them in order.
    pub(super) fn reordered(&self) -> usize {
        match self {
            Self::H264(..) | Self::H265(..) => REORDERED,
            Self::Av1(_) => 0,
        }
    }

    /// Runs `job` with an encoder on `threads`, or as many as it takes by itself.
    pub(super) fn run<R>(
        self,
        threads: Option<Threads>,
        job: impl FnOnce(&mut dyn Codes) -> Result<R, Error>,
    ) -> Result<R, Error> {
        let limits = Limits::default();
        match self {
            Self::H264(settings, signal) => {
                let threads = threads.unwrap_or_else(h264::default_threads);
                h264::encode_described(settings, signal, threads, &limits, |encoder| job(encoder))
            }
            Self::H265(settings, speed, described) => {
                let threads = threads.unwrap_or_else(h265::default_threads);
                h265::encode(settings, threads, &limits, |encoder| {
                    encoder.describe(described)?;
                    encoder.set_speed(speed)?;
                    job(encoder)
                })
            }
            Self::Av1(settings) => {
                let threads = threads.unwrap_or_else(pieria_av1enc::default_threads);
                job(&mut settings.open(threads, &limits)?)
            }
        }
    }
}
