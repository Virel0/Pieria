//! Making a decoder from a stream's setup, and what it does with SBR: decoded when the setup
//! signals it, stepped over when the setup says there's none, and otherwise decided by the
//! first frame, as ffmpeg decides (`docs/decisions/aac-he-signalling.md`).

use pieria_core::Error;
use pieria_headers::aac::{AacConfig, AdtsHeader, SAMPLE_RATES, parse_audio_specific_config};

use super::{Decoder, Signal, layout_of};
use crate::bits::Bits;
use crate::ics::Rate;
use crate::program::Program;
use crate::sbr::{self, OUTPUT};
use crate::spectrum::Noise;

fn unsupported(what: &'static str) -> Error {
    Error::Unsupported { at: 0, what }
}

impl Decoder {
    /// A decoder for AAC LC at `sample_rate` with channel configuration `configuration`: 0 to
    /// 7, 11 (6.1) or 12 (7.1, which ffmpeg's encoder writes). With 0 a program configuration gives the channels, from the first frame that carries
    /// one (frames before it are refused, as ffmpeg refuses them) or from
    /// [`Decoder::from_audio_specific_config`]. The configurations whose layout wasn't observed
    /// are refused. A frame carrying SBR data is refused as HE-AAC: [`Decoder::from_config`]
    /// and [`Decoder::from_adts`] decode it.
    pub fn new(sample_rate: u32, configuration: u8) -> Result<Self, Error> {
        let index = SAMPLE_RATES
            .iter()
            .position(|&r| r == sample_rate)
            .ok_or(unsupported("an AAC sample rate not measured"))?;
        let rate = Rate::new(index).ok_or(unsupported("an AAC sample rate not measured"))?;
        if configuration != 0 && layout_of(configuration).is_none() {
            return Err(unsupported(
                "an AAC channel configuration other than 0 to 7, 11 and 12",
            ));
        }
        let mut out = Self {
            rate,
            sample_rate,
            configuration,
            layout: Vec::new(),
            program: None,
            channels: Vec::new(),
            mid_side: Vec::new(),
            synth: Vec::new(),
            kept: Vec::new(),
            noise: Noise::default(),
            out: Vec::new(),
            sbr: Vec::new(),
            sbr_count: 0,
            signal: Signal::Refuse,
            with_sbr: None,
            stereo: false,
            sbr_out: Vec::new(),
            before: None,
            coupling: Vec::new(),
            given: false,
        };
        out.use_configuration();
        Ok(out)
    }

    /// A decoder for the stream an AudioSpecificConfig describes, as [`Decoder::from_config`]
    /// makes it, laid out by the program configuration the config carries when its channel
    /// configuration is 0.
    pub fn from_audio_specific_config(config: &[u8]) -> Result<Self, Error> {
        let mut out = Self::from_config(&parse_audio_specific_config(config)?)?;
        if let Some(program) = Program::from_audio_specific_config(config)? {
            out.set_program(program);
        }
        Ok(out)
    }

    /// A decoder for a stream known to carry SBR (HE-AAC): `sample_rate` the core's,
    /// configuration 1 or 2, whose fill elements' place for more channels wasn't observed.
    /// Each frame gives 2048 samples a channel at twice the core's rate; one without SBR data
    /// gives the core alone at that rate (`docs/decisions/aac-sbr-decode.md`). A mono core
    /// gives two channels: the same, as ffmpeg gives them, until its SBR data carries
    /// parametric stereo (HE-AACv2), which makes them from then on
    /// (`docs/decisions/aac-ps-decode.md`). Its data needs an SBR header to be read, so a
    /// stream entered between headers gives two channels the same until one, as ffmpeg does.
    pub fn new_sbr(sample_rate: u32, configuration: u8) -> Result<Self, Error> {
        let mut out = Self::new(sample_rate, configuration)?;
        out.start_sbr(configuration == 1)?;
        Ok(out)
    }

    /// A decoder for the stream an AudioSpecificConfig describes (MP4's `esds`, Matroska's
    /// codec private data). Its SBR, as ffmpeg takes it: decoded when the config signals it
    /// (a mono core then gives two channels, with parametric stereo where its data carries
    /// it, unless the config's parametric stereo extension says there's none: then one, the
    /// data stepped over, as ffmpeg gives it), stepped over when the config says there's none,
    /// and otherwise decoded if the first frame carries it. Refused: SBR to a rate other than
    /// twice the core's, and object types other than AAC LC.
    pub fn from_config(config: &AacConfig) -> Result<Self, Error> {
        if config.object_type != 2 {
            return Err(unsupported("an AAC object type other than LC"));
        }
        let mut out = Self::new(config.sample_rate, config.channel_configuration)?;
        match config.sbr {
            Some(true) => {
                if config.sbr_sample_rate != config.sample_rate.checked_mul(2) {
                    return Err(unsupported("SBR to a rate other than twice the core's"));
                }
                out.start_sbr(out.configuration == 1 && (config.ps || !config.ps_extension))?;
            }
            Some(false) => out.signal = Signal::Ignore,
            None => out.signal = Signal::FirstFrame,
        }
        Ok(out)
    }

    /// A decoder for the stream an ADTS header starts, whose header describes the core: SBR
    /// is decoded if the first frame carries it, as ffmpeg decides.
    pub fn from_adts(header: &AdtsHeader) -> Result<Self, Error> {
        if header.object_type != 2 {
            return Err(Error::Unsupported {
                at: 2,
                what: "an AAC object type other than LC",
            });
        }
        let mut out = Self::new(header.sample_rate, header.channel_configuration)?;
        out.signal = Signal::FirstFrame;
        Ok(out)
    }

    /// Turns SBR on, giving a mono core's output as two channels with `stereo`. Refused with
    /// a program configuration, from the setup or the deciding frame.
    fn start_sbr(&mut self, stereo: bool) -> Result<(), Error> {
        if self.configuration == 0 || self.program.is_some() {
            return Err(self.refuse("SBR with a program configuration"));
        }
        if !(1..=2).contains(&self.configuration) {
            return Err(self.refuse("SBR with more than two channels"));
        }
        let index = SAMPLE_RATES
            .iter()
            .position(|&r| r == self.sample_rate)
            .unwrap_or_default();
        self.with_sbr = Some(if stereo {
            sbr::Element::new_stereo(index)
        } else {
            sbr::Element::new(index, self.configuration == 2)
        });
        self.stereo = stereo;
        let channels = usize::from(self.configuration) + usize::from(stereo);
        self.sbr_out = vec![0.0; channels * OUTPUT];
        self.signal = Signal::Decode;
        Ok(())
    }

    /// The first frame read decides: SBR is decoded if it carries SBR data, and stepped over
    /// from then on if it doesn't.
    pub(super) fn decide(&mut self) -> Result<(), Error> {
        if self.sbr_count == 0 {
            self.signal = Signal::Ignore;
            return Ok(());
        }
        self.start_sbr(self.configuration == 1)
    }

    /// Refuses this frame and every one after it, for `what`.
    pub(super) fn refuse(&mut self, what: &'static str) -> Error {
        self.signal = Signal::Unsupported(what);
        unsupported(what)
    }
}

/// What the fill elements of a frame carry, as [`extensions`] reads them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Extensions {
    /// Whether SBR data: what ffmpeg decides a stream's SBR by when its setup doesn't say.
    pub sbr: bool,
    /// Whether a mono core's SBR data carries parametric stereo (HE-AACv2); None when the
    /// data doesn't read on its own, as data without its header doesn't.
    pub parametric_stereo: Option<bool>,
}

/// What the fill elements of `frame`, a raw frame of an AAC LC stream at `sample_rate` with
/// channel configuration `configuration`, carry, as the decoder reads them; None for a frame
/// or setup it doesn't read, which with configuration 0 includes a frame without its own
/// program configuration.
pub fn extensions(sample_rate: u32, configuration: u8, frame: &[u8]) -> Option<Extensions> {
    let mut decoder = Decoder::new(sample_rate, configuration).ok()?;
    decoder.read_frame(&mut Bits::new(frame)).ok()?;
    let Some(fill) = decoder.sbr.get(..decoder.sbr_count).and_then(|f| f.first()) else {
        return Some(Extensions {
            sbr: false,
            parametric_stereo: Some(false),
        });
    };
    let data = fill.bytes.get(..fill.len).unwrap_or_default();
    let parametric_stereo = if configuration == 1 {
        let index = SAMPLE_RATES.iter().position(|&r| r == sample_rate)?;
        let payload = sbr::read(data, false, index, &mut None).ok();
        payload.map(|p| sbr::extension(data, &p) == Some(sbr::PARAMETRIC_STEREO))
    } else {
        Some(false)
    };
    Some(Extensions {
        sbr: true,
        parametric_stereo,
    })
}

#[cfg(test)]
mod tests;
