//! Making a decoder from a stream's setup, and what it does with SBR: decoded when the setup
//! signals it, stepped over when the setup says there's none, and otherwise decided by the
//! first frame, as ffmpeg decides (`docs/decisions/aac-he-signalling.md`).

use pieria_core::Error;
use pieria_headers::aac::{AacConfig, AdtsHeader, SAMPLE_RATES, parse_audio_specific_config};

use super::{Decoder, Signal, Slot, layout_of};
use crate::bits::Bits;
use crate::ics::Rate;
use crate::program::{Element, Program};
use crate::sbr::{self, OUTPUT};
use crate::spectrum::Noise;

fn unsupported(what: &'static str) -> Error {
    Error::Unsupported { at: 0, what }
}

/// Whether frames of `object_type` decode as AAC LC's: LC's own (2), and AAC SSR's (3), whose
/// frames ffmpeg decodes as LC's, from configs and ADTS headers alike; gain control, SSR's own
/// tool, is refused frame by frame as under LC (`docs/observations/aac-latm.md`).
fn decodes_as_lc(object_type: u8) -> bool {
    matches!(object_type, 2 | 3)
}

impl Decoder {
    /// The bytes the last frame decoded took of those given: data may follow it.
    pub fn taken(&self) -> usize {
        self.taken
    }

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
            framed: false,
            adts: false,
            taken: 0,
        };
        out.use_configuration();
        Ok(out)
    }

    /// A decoder for the stream an AudioSpecificConfig describes, as [`Decoder::from_config`]
    /// makes it, laid out by the program configuration the config carries when its channel
    /// configuration is 0.
    pub fn from_audio_specific_config(config: &[u8]) -> Result<Self, Error> {
        let program = Program::from_audio_specific_config(config)?;
        Self::laid_out(&parse_audio_specific_config(config)?, program)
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
        out.start_sbr(true)?;
        Ok(out)
    }

    /// A decoder for the stream an AudioSpecificConfig describes (MP4's `esds`, Matroska's
    /// codec private data). Its SBR, as ffmpeg takes it: decoded when the config signals it
    /// (a mono core then gives two channels, with parametric stereo where its data carries
    /// it, unless the config's parametric stereo extension says there's none: then one, the
    /// data stepped over, as ffmpeg gives it), stepped over when the config says there's none,
    /// and otherwise decoded if the first frame carries it. Refused: SBR to a rate other than
    /// twice the core's, and object types other than AAC LC and SSR.
    pub fn from_config(config: &AacConfig) -> Result<Self, Error> {
        Self::laid_out(config, None)
    }

    /// [`Decoder::from_config`], laid out by `program` before SBR starts.
    fn laid_out(config: &AacConfig, program: Option<Program>) -> Result<Self, Error> {
        if !decodes_as_lc(config.object_type) {
            return Err(unsupported("an AAC object type other than LC"));
        }
        let mut out = Self::new(config.sample_rate, config.channel_configuration)?;
        if let Some(program) = program {
            out.set_program(program);
        }
        match config.sbr {
            Some(true) => {
                if config.sbr_sample_rate != config.sample_rate.checked_mul(2) {
                    return Err(unsupported("SBR to a rate other than twice the core's"));
                }
                out.start_sbr(config.ps || !config.ps_extension)?;
            }
            Some(false) => out.signal = Signal::Ignore,
            None => out.signal = Signal::FirstFrame,
        }
        Ok(out)
    }

    /// A decoder for the stream an ADTS header starts, whose header describes the core: SBR
    /// is decoded if the first frame carries it, as ffmpeg decides.
    pub fn from_adts(header: &AdtsHeader) -> Result<Self, Error> {
        if !decodes_as_lc(header.object_type) {
            return Err(Error::Unsupported {
                at: 2,
                what: "an AAC object type other than LC",
            });
        }
        let mut out = Self::new(header.sample_rate, header.channel_configuration)?;
        out.signal = Signal::FirstFrame;
        Ok(out)
    }

    /// Turns SBR on for a layout of one single channel or one pair, a program configuration's
    /// as a channel configuration's, giving a mono core's output as two channels with `two`.
    fn start_sbr(&mut self, two: bool) -> Result<(), Error> {
        let pair = match self.sbr_core() {
            Ok(pair) => pair,
            Err(what) => return Err(self.refuse(what)),
        };
        let stereo = two && !pair;
        let index = SAMPLE_RATES
            .iter()
            .position(|&r| r == self.sample_rate)
            .unwrap_or_default();
        self.with_sbr = Some(if stereo {
            sbr::Element::new_stereo(index)
        } else {
            sbr::Element::new(index, pair)
        });
        self.stereo = stereo;
        let channels = 1 + usize::from(pair) + usize::from(stereo);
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
        self.start_sbr(true)
    }

    /// Whether the layout SBR is decoded with is one pair rather than one single channel; or
    /// why SBR isn't decoded with it: the fill elements' place with more channels wasn't
    /// observed, and coupling channels with SBR weren't measured.
    fn sbr_core(&self) -> Result<bool, &'static str> {
        if !self.coupling.is_empty() {
            return Err("SBR with coupling channels");
        }
        match self.layout.as_slice() {
            [one] if one.element == Element::Single => Ok(false),
            [one] if one.element == Element::Pair => Ok(true),
            [] => Err("SBR before a program configuration gives the channels"),
            _ => Err("SBR with more than two channels, or a low-frequency channel"),
        }
    }

    /// Whether the frame being decoded, with SBR decoded, changed the layout in a way SBR can't
    /// go on through, and why. ffmpeg's output went on unchanged through a program naming
    /// the same kind of element.
    pub(super) fn sbr_layout_change(&self) -> Option<&'static str> {
        let before = self.before.as_ref()?;
        let kinds = |slots: &[Slot]| slots.iter().map(|s| s.element).collect::<Vec<_>>();
        (kinds(before.layout()) != kinds(&self.layout) || !self.coupling.is_empty())
            .then_some("SBR with a program configuration that changes the channels")
    }

    /// Why a frame with a program of its own can't be decoded with SBR as ffmpeg decodes it: in
    /// ADTS under configuration 1, whose next header lays the frames out by the configuration
    /// again, ffmpeg's output of a mono core went wrong for the next two frames
    /// (`docs/observations/aac-program-config.md`). Raw frames, and ADTS frames without a
    /// program, decode on.
    pub(super) fn adts_mono_program(&self) -> Option<&'static str> {
        let sbr =
            self.with_sbr.is_some() || (self.signal == Signal::FirstFrame && self.sbr_count > 0);
        let mono = sbr && matches!(self.sbr_core(), Ok(false));
        (self.adts && self.framed && mono && self.configuration != 0)
            .then_some("SBR with a program configuration in a frame of a mono ADTS stream")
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
    extensions_in(None, sample_rate, configuration, frame)
}

/// [`extensions`] for a frame laid out by `program`, the program configuration of its
/// stream's config, unless the frame brings its own.
pub fn extensions_in(
    program: Option<&Program>,
    sample_rate: u32,
    configuration: u8,
    frame: &[u8],
) -> Option<Extensions> {
    let mut decoder = Decoder::new(sample_rate, configuration).ok()?;
    if let Some(program) = program {
        decoder.set_program(program.clone());
    }
    decoder.read_frame(&mut Bits::new(frame)).ok()?;
    let Some(fill) = decoder.sbr.get(..decoder.sbr_count).and_then(|f| f.first()) else {
        return Some(Extensions {
            sbr: false,
            parametric_stereo: Some(false),
        });
    };
    let data = fill.bytes.get(..fill.len).unwrap_or_default();
    let mono = matches!(decoder.layout.as_slice(), [one] if one.element == Element::Single);
    let parametric_stereo = if mono {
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
