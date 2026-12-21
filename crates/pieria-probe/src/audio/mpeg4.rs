//! AAC's details: from its AudioSpecificConfig (as MP4 and Matroska carry it, or inside LATM),
//! or from ADTS headers, with what its first frame says of SBR and parametric stereo.

use pieria_headers::{aac, latm};

use crate::report::{Audio, AudioProfile};
use crate::speakers;

pub(super) fn aac_details(private: &[u8], frames: &[&[u8]]) -> Option<Audio> {
    let c = aac::parse_audio_specific_config(private).ok()?;
    // A program configuration's channels, as the decoder lays them out where it can.
    let program = pieria_aac::Program::from_audio_specific_config(private)
        .ok()
        .flatten();
    let channels = program.as_ref().map(|p| p.channels() as u8).or(c.channels);
    config_details(aac::AacConfig { channels, ..c }, program.as_ref(), frames)
}

/// AAC in LATM, from its elements (`frames`, each with its config's presence bit): the config
/// they carry as the stream's, or the AudioSpecificConfig its container gives (`private`), and
/// the raw frames they carry, read as ffmpeg's decoder reads them
/// (`docs/observations/aac-latm.md`).
pub(super) fn latm_details(private: Option<&[u8]>, frames: &[&[u8]]) -> Option<Audio> {
    let found = latm::stream_config(frames.iter().copied());
    let config = match (found, private) {
        (Some(c), _) => c,
        (None, Some(p)) => {
            latm::StreamMuxConfig::from_audio(aac::parse_audio_specific_config(p).ok()?)
        }
        (None, None) => return None,
    };
    let mut demuxer = latm::Demuxer::with_config(config);
    let raw: Vec<Vec<u8>> = frames
        .iter()
        .take(aac::SBR_FRAMES)
        .filter_map(|f| {
            let payload = demuxer.element(f, true).ok()?;
            (payload.config.audio == config.audio).then(|| payload.data.to_vec())
        })
        .collect();
    let raw: Vec<&[u8]> = raw.iter().map(Vec::as_slice).collect();
    // ffprobe reports SBR's output at twice the core's rate where the config gives a higher
    // rate than the core's, else at the core's.
    let mut audio = config.audio;
    if audio.sbr == Some(true) {
        let higher = audio.sbr_sample_rate.is_none_or(|r| r > audio.sample_rate);
        let factor = if higher { 2 } else { 1 };
        audio.sbr_sample_rate = audio.sample_rate.checked_mul(factor);
    }
    config_details(audio, None, &raw)
}

/// AAC's details from its AudioSpecificConfig `c` and its first raw frames.
fn config_details(
    c: aac::AacConfig,
    program: Option<&pieria_aac::Program>,
    frames: &[&[u8]],
) -> Option<Audio> {
    let first = first_frame(
        program,
        c.sample_rate,
        c.channel_configuration,
        frames.iter().copied(),
    );
    // Without a signal in the config, the first frame decides, as ffmpeg decides; where the
    // decoder can't read it, the last elements of the first frames tell.
    let sbr = c
        .sbr
        .or(first.map(|f| f.sbr))
        .or_else(|| aac::sbr_in_frames(c.channels?, frames.iter().copied()));
    let ps = if c.ps_extension || c.ps {
        Some(c.ps)
    } else {
        first.and_then(|f| f.parametric_stereo)
    };
    aac_audio(
        c.object_type,
        c.sample_rate,
        c.channels,
        Sbr {
            sbr,
            rate: c.sbr_sample_rate,
            ps,
            mono: c.ps_extension && !c.ps,
            signalled: c.sbr.is_some(),
        },
    )
    .map(|a| with_aac_speakers(a, c.channel_configuration, program))
}

/// `a` with the speakers of AAC's channel configuration `configuration`, as ffprobe names its
/// layouts (`crate::speakers::from_aac`), or for configuration 0 those its `program` places,
/// where one is read; a mono core decoded to stereo feeds a pair.
fn with_aac_speakers(
    mut a: Audio,
    configuration: u8,
    program: Option<&pieria_aac::Program>,
) -> Audio {
    let program = program.filter(|_| configuration == 0);
    let mono = configuration == 1 || program.is_some_and(|p| p.channels() == 1);
    a.speakers = if mono && a.channels == Some(2) {
        Some(speakers::L | speakers::R)
    } else if let Some(p) = program.filter(|p| a.channels == Some(p.channels() as u32)) {
        Some(super::mask(speakers::from_aac_program(p.speakers())))
    } else {
        speakers::from_aac(configuration)
    };
    a
}

/// AAC from ADTS frames: the header describes only the core, and the first frame with the
/// first one's header tells whether SBR is there, as ffmpeg decides; where the decoder can't
/// read it, the last elements of the first frames tell.
pub(super) fn adts_details(frames: &[&[u8]]) -> Option<Audio> {
    let h = aac::parse_adts(frames.first()?).ok()?;
    // Only frames like the first, as the decoder refuses the others.
    let raw = frames.iter().filter_map(|f| {
        let g = aac::parse_adts(f).ok()?;
        let like = (g.object_type, g.sample_rate, g.channel_configuration)
            == (h.object_type, h.sample_rate, h.channel_configuration);
        f.get(g.header_size..g.frame_length).filter(|_| like)
    });
    let first = first_frame(None, h.sample_rate, h.channel_configuration, raw.clone());
    // Configuration 0: the program configuration the first frame starts with, as ffmpeg's
    // encoder writes it, gives the channels.
    let program = frames
        .first()
        .filter(|_| h.channel_configuration == 0)
        .and_then(|f| f.get(h.header_size..h.frame_length))
        .and_then(|f| pieria_aac::Program::from_frame(f)?.ok());
    let channels = h
        .channels
        .or_else(|| Some(program.as_ref()?.channels() as u8));
    let sbr = first
        .map(|f| f.sbr)
        .or_else(|| channels.and_then(|ch| aac::sbr_in_frames(ch, raw)));
    let ps = first.and_then(|f| f.parametric_stereo);
    let sbr = Sbr {
        sbr,
        rate: None,
        ps,
        mono: false,
        signalled: false,
    };
    aac_audio(h.object_type, h.sample_rate, channels, sbr)
        .map(|a| with_aac_speakers(a, h.channel_configuration, program.as_ref()))
}

/// What the first of `frames` the decoder reads carries, laid out by `program`, the config's
/// program configuration where it has one; None if it reads none of them.
pub(super) fn first_frame<'a>(
    program: Option<&pieria_aac::Program>,
    rate: u32,
    configuration: u8,
    frames: impl IntoIterator<Item = &'a [u8]>,
) -> Option<pieria_aac::Extensions> {
    frames
        .into_iter()
        .find_map(|f| pieria_aac::extensions_in(program, rate, configuration, f))
}

/// What's known of an AAC stream's SBR: whether it's there, the output rate its setup gives,
/// whether parametric stereo is, whether the setup says a mono core stays mono, and whether
/// the setup said anything about SBR.
#[derive(Debug, Clone, Copy)]
struct Sbr {
    sbr: Option<bool>,
    rate: Option<u32>,
    ps: Option<bool>,
    mono: bool,
    signalled: bool,
}

/// AAC's details from its object type, core and SBR (`docs/decisions/aac-he-signalling.md`).
/// - With SBR the output rate is the signalled one, else twice the core's, as ffmpeg gives it.
/// - A mono core with SBR decodes to stereo, with parametric stereo or without, as ffmpeg
///   decodes it, unless the config's parametric stereo extension says there's none. Whether
///   it's HE-AACv2 is told by the config or the first frame's SBR data; when neither tells,
///   as for data without its header, the profile is ffprobe's: HE-AACv2 where nothing
///   signalled SBR, HE-AAC where the config did.
/// - Without knowing about SBR, only a count of two channels or more is told, as only a mono
///   core can become stereo.
fn aac_audio(
    object_type: u8,
    core_rate: u32,
    core_channels: Option<u8>,
    sbr: Sbr,
) -> Option<Audio> {
    let output_rate = sbr.rate.or(core_rate.checked_mul(2));
    let channels = core_channels.map(u32::from);
    let mono = core_channels == Some(1);
    let (profile, sample_rate, channels) = match (object_type, sbr.sbr, sbr.ps) {
        (2, Some(true), Some(true)) => (Some(AudioProfile::HeAacV2), output_rate, Some(2)),
        (2, Some(true), _) if mono && sbr.mono => (Some(AudioProfile::HeAac), output_rate, Some(1)),
        // Neither the config nor the first frame tells: ffprobe's names, HE-AACv2 where
        // nothing signalled SBR, HE-AAC where the config did.
        (2, Some(true), None) if mono && !sbr.signalled => {
            (Some(AudioProfile::HeAacV2), output_rate, Some(2))
        }
        (2, Some(true), _) if mono => (Some(AudioProfile::HeAac), output_rate, Some(2)),
        (2, Some(true), _) => (Some(AudioProfile::HeAac), output_rate, channels),
        (2, Some(false), _) => (Some(AudioProfile::AacLc), Some(core_rate), channels),
        (2, None, _) => (None, None, channels.filter(|c| *c >= 2)),
        (23, ..) => (Some(AudioProfile::AacLd), Some(core_rate), channels),
        (39, ..) => (Some(AudioProfile::AacEld), Some(core_rate), channels),
        _ => return None,
    };
    Some(Audio {
        sample_rate,
        channels,
        speakers: None,
        bit_depth: None,
        profile,
        encoder_delay: None,
        atmos: Some(false),
        dts_x: None,
    })
}
