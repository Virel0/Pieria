//! An audio stream's details from its codec's own headers: AAC's AudioSpecificConfig, AC-3 and
//! E-AC-3 frames or MP4's `dac3` and `dec3`, DTS frames with their DTS-HD substream, DTS-UHD's
//! `udts`, TrueHD's major sync, Opus's identification header or `dOps`, Vorbis's identification
//! header, and FLAC's STREAMINFO however it's carried. What a codec's headers don't give comes from the container.

use pieria_headers::{aac, ac3, dts, dts_uhd, eac3, flac, latm, lpcm_bluray, opus, truehd, vorbis};

use crate::Codec;
use crate::report::{Audio, AudioProfile};
use crate::speakers;

/// What the container says about an audio stream.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Container {
    pub sample_rate: Option<u32>,
    pub channels: Option<u32>,
    pub bit_depth: Option<u8>,
}

/// A codec's setup data, in the form its container carries it.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Setup<'a> {
    /// None, or none Pieria reads.
    None,
    /// AAC's AudioSpecificConfig.
    AacConfig(&'a [u8]),
    /// Opus's `OpusHead`, as Matroska carries it.
    OpusHead(&'a [u8]),
    /// MP4's `dOps`.
    Dops(&'a [u8]),
    /// Vorbis's identification header.
    VorbisIdentification(&'a [u8]),
    /// FLAC's marker and metadata blocks, as Matroska carries them.
    FlacStream(&'a [u8]),
    /// MP4's `dfLa`.
    Dfla(&'a [u8]),
    /// MP4's `dac3`.
    Dac3(&'a [u8]),
    /// MP4's `dec3`.
    Dec3(&'a [u8]),
    /// MP4's `udts`.
    Udts(&'a [u8]),
    /// The header before a Blu-ray LPCM packet's samples, and what follows it.
    BluRayLpcm(&'a [u8]),
}

/// The details of an audio stream of `codec`, from its `setup` data, its first `frame` if the
/// codec keeps its description there, and what the container says.
pub(crate) fn audio(codec: &Codec, setup: Setup<'_>, frames: &[&[u8]], c: Container) -> Audio {
    let frame = frames.first().copied();
    let from_codec = match (codec, setup) {
        (Codec::Aac, Setup::AacConfig(d)) => aac_details(d, frames),
        (Codec::Aac, Setup::None) => adts_details(frames),
        (Codec::AacLatm, Setup::AacConfig(d)) => latm_details(Some(d), frames),
        (Codec::AacLatm, _) => latm_details(None, frames),
        (Codec::Pcm, Setup::BluRayLpcm(d)) => lpcm_bluray_details(d),
        (Codec::Ac3, Setup::Dac3(d)) => dac3_details(d).or_else(|| frame.and_then(dolby)),
        (Codec::Eac3, Setup::Dec3(d)) => dec3_details(d).or_else(|| frame.and_then(dolby)),
        (Codec::Ac3 | Codec::Eac3, _) => frame.and_then(dolby),
        (Codec::Dts, _) => frame.and_then(dts_details),
        (Codec::Mp1 | Codec::Mp2 | Codec::Mp3, _) => frame.and_then(mpeg_details),
        (Codec::DtsUhd, Setup::Udts(d)) => udts_details(d),
        (Codec::TrueHd, _) => frame.and_then(truehd_details),
        (Codec::Opus, Setup::OpusHead(d)) => opus_details(opus::parse_opus_head(d).ok()),
        (Codec::Opus, Setup::Dops(d)) => opus_details(opus::parse_dops(d).ok()),
        (Codec::Vorbis, Setup::VorbisIdentification(d)) => {
            vorbis_details(vorbis::parse_identification(d).ok())
        }
        (Codec::Flac, Setup::FlacStream(d)) => flac_details(flac::parse_header(d).ok()),
        (Codec::Flac, Setup::Dfla(d)) => flac_details(flac::parse_dfla(d).ok()),
        _ => None,
    };
    let mut a = from_codec.unwrap_or(Audio {
        sample_rate: None,
        channels: None,
        speakers: None,
        bit_depth: None,
        profile: None,
        encoder_delay: None,
        atmos: None,
        dts_x: None,
    });
    a.sample_rate = a.sample_rate.or(c.sample_rate);
    a.channels = a.channels.or(c.channels);
    // Lossy codecs have no bit depth, whatever the container's field says.
    if matches!(
        codec,
        Codec::Pcm | Codec::Flac | Codec::Alac | Codec::WavPack | Codec::TrueHd | Codec::Dts
    ) {
        a.bit_depth = a.bit_depth.or(c.bit_depth);
    }
    if a.atmos.is_none() && !matches!(codec, Codec::TrueHd | Codec::Eac3 | Codec::Other(_)) {
        a.atmos = Some(false);
    }
    a
}

fn aac_details(private: &[u8], frames: &[&[u8]]) -> Option<Audio> {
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
fn latm_details(private: Option<&[u8]>, frames: &[&[u8]]) -> Option<Audio> {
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
    .map(|a| with_aac_speakers(a, c.channel_configuration))
}

/// `a` with the speakers of AAC's channel configuration `configuration`, as ffprobe names its
/// layouts (`crate::speakers::from_aac`); a mono core decoded to stereo feeds a pair.
fn with_aac_speakers(mut a: Audio, configuration: u8) -> Audio {
    a.speakers = match (configuration, a.channels) {
        (1, Some(2)) => Some(speakers::L | speakers::R),
        (configuration, _) => speakers::from_aac(configuration),
    };
    a
}

/// AAC from ADTS frames: the header describes only the core, and the first frame with the
/// first one's header tells whether SBR is there, as ffmpeg decides; where the decoder can't
/// read it, the last elements of the first frames tell.
fn adts_details(frames: &[&[u8]]) -> Option<Audio> {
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
    let channels = h.channels.or_else(|| {
        let frame = frames.first()?.get(h.header_size..h.frame_length)?;
        Some(pieria_aac::Program::from_frame(frame)?.ok()?.channels() as u8)
    });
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
        .map(|a| with_aac_speakers(a, h.channel_configuration))
}

/// What the first of `frames` the decoder reads carries, laid out by `program`, the config's
/// program configuration where it has one; None if it reads none of them.
fn first_frame<'a>(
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

/// Blu-ray's LPCM, from the header before its samples. Its channel codes were observed with
/// their counts, not their speakers, so no speakers are given.
fn lpcm_bluray_details(packet: &[u8]) -> Option<Audio> {
    let h = lpcm_bluray::parse_header(packet).ok()?;
    Some(Audio {
        sample_rate: Some(h.sample_rate),
        channels: Some(u32::from(h.channels)),
        speakers: None,
        bit_depth: Some(h.bits),
        profile: None,
        encoder_delay: None,
        atmos: Some(false),
        dts_x: None,
    })
}

/// AC-3 or E-AC-3: the program the frame starts, its dependent substreams included.
fn dolby(frame: &[u8]) -> Option<Audio> {
    let p = eac3::program(frame).ok()?;
    let atmos = match (p.joc, p.additional_info_read) {
        (Some(_), _) => Some(true),
        (None, true) => Some(false),
        (None, false) => None,
    };
    Some(Audio {
        sample_rate: Some(p.sample_rate),
        channels: Some(pieria_headers::ac3::channel_count(p.locations)),
        speakers: Some(speakers::from_ac3(p.locations)),
        bit_depth: None,
        profile: None,
        encoder_delay: None,
        atmos,
        dts_x: None,
    })
}

/// AC-3, from MP4's `dac3`.
fn dac3_details(box_body: &[u8]) -> Option<Audio> {
    let c = ac3::parse_dac3(box_body).ok()?;
    Some(Audio {
        sample_rate: Some(c.sample_rate),
        channels: Some(ac3::channel_count(c.locations())),
        speakers: Some(speakers::from_ac3(c.locations())),
        bit_depth: None,
        profile: None,
        encoder_delay: None,
        atmos: Some(false),
        dts_x: None,
    })
}

/// E-AC-3, from MP4's `dec3`: the first independent substream with its dependents' channels,
/// and the JOC extension if the box signals it.
fn dec3_details(box_body: &[u8]) -> Option<Audio> {
    let c = eac3::parse_dec3(box_body).ok()?;
    let s = c.substreams.first()?;
    Some(Audio {
        sample_rate: Some(s.sample_rate),
        channels: Some(ac3::channel_count(s.locations())),
        speakers: Some(speakers::from_ac3(s.locations())),
        bit_depth: None,
        profile: None,
        encoder_delay: None,
        atmos: Some(c.joc.is_some()),
        dts_x: None,
    })
}

/// DTS-UHD, from MP4's `udts`: its channel mask is the speaker mask's own bit order.
fn udts_details(box_body: &[u8]) -> Option<Audio> {
    let c = dts_uhd::parse_udts(box_body).ok()?;
    let layout = c.layout?;
    Some(Audio {
        sample_rate: Some(layout.sample_rate),
        channels: (layout.channel_mask != 0).then(|| layout.channel_mask.count_ones()),
        speakers: (layout.channel_mask != 0).then_some(layout.channel_mask),
        bit_depth: None,
        profile: None,
        encoder_delay: None,
        atmos: Some(false),
        dts_x: None,
    })
}

/// MPEG audio: the rate and channels its first frame header gives, as ffprobe gives them for
/// a stream whose container says neither, as a transport stream's doesn't: one channel in mono
/// mode, two in the others; mono feeds the centre speaker and the others a pair, as ffprobe's
/// `mono` and `stereo` layouts name them.
fn mpeg_details(frame: &[u8]) -> Option<Audio> {
    let header = pieria_mp3::Header::parse(frame).ok()?;
    let channels = u32::try_from(header.channels()).ok();
    Some(Audio {
        sample_rate: Some(header.sample_rate()),
        channels,
        speakers: match channels {
            Some(1) => Some(speakers::C),
            Some(2) => Some(speakers::L | speakers::R),
            _ => None,
        },
        bit_depth: None,
        profile: None,
        encoder_delay: None,
        atmos: None,
        dts_x: None,
    })
}

/// DTS: its DTS-HD substream's first asset when there is one, else its core.
fn dts_details(frame: &[u8]) -> Option<Audio> {
    let f = dts::describe(frame).ok()?;
    let profile = match f.kind() {
        dts::DtsKind::Core => AudioProfile::Dts,
        dts::DtsKind::Es => AudioProfile::DtsEs,
        dts::DtsKind::Core96 => AudioProfile::Dts96,
        dts::DtsKind::HdHighResolution => AudioProfile::DtsHdHra,
        dts::DtsKind::HdMasterAudio => AudioProfile::DtsHdMa,
        dts::DtsKind::Express => AudioProfile::DtsExpress,
    };
    let asset = f
        .substream
        .as_ref()
        .and_then(|s| s.assets.first().copied())
        .filter(|a| a.channels.is_some());
    let dts_x = asset.and_then(|a| a.dts_x);
    let (sample_rate, channels, bit_depth, speakers) = match (asset, f.core) {
        (Some(a), _) => (
            a.sample_rate,
            a.channels.map(u32::from),
            a.bit_depth,
            a.speakers.map(speakers::from_dts),
        ),
        (None, Some(c)) => (Some(c.sample_rate), c.channels, c.source_bits, None),
        (None, None) => (None, None, None, None),
    };
    Some(Audio {
        sample_rate,
        channels,
        speakers,
        bit_depth,
        profile: Some(profile),
        encoder_delay: None,
        atmos: Some(false),
        dts_x,
    })
}

/// TrueHD: whether it carries Atmos, from its first major sync; the rest from the container.
fn truehd_details(frame: &[u8]) -> Option<Audio> {
    let sync = truehd::find_major_sync(frame).ok()??;
    Some(Audio {
        sample_rate: None,
        channels: None,
        speakers: None,
        bit_depth: None,
        profile: None,
        encoder_delay: None,
        atmos: sync.atmos,
        dts_x: None,
    })
}

fn opus_details(header: Option<opus::OpusConfig>) -> Option<Audio> {
    let h = header?;
    let speakers = (h.mapping_family <= 1)
        .then(|| speakers::from_xiph(h.channels.into()))
        .flatten();
    Some(Audio {
        sample_rate: Some(48_000),
        channels: Some(h.channels.into()),
        speakers,
        bit_depth: None,
        profile: None,
        encoder_delay: Some(h.pre_skip.into()),
        atmos: Some(false),
        dts_x: None,
    })
}

/// Vorbis: its channels feed the speakers of the order Vorbis I defines (4.3.9) for up to eight.
fn vorbis_details(header: Option<vorbis::Identification>) -> Option<Audio> {
    let h = header?;
    Some(Audio {
        sample_rate: Some(h.sample_rate),
        channels: Some(h.channels.into()),
        speakers: speakers::from_xiph(h.channels.into()),
        bit_depth: None,
        profile: None,
        encoder_delay: None,
        atmos: Some(false),
        dts_x: None,
    })
}

fn flac_details(info: Option<flac::StreamInfo>) -> Option<Audio> {
    let s = info?;
    Some(Audio {
        sample_rate: Some(s.sample_rate),
        channels: Some(s.channels.into()),
        speakers: speakers::from_xiph(s.channels.into()),
        bit_depth: Some(s.bits_per_sample),
        profile: None,
        encoder_delay: None,
        atmos: Some(false),
        dts_x: None,
    })
}

#[cfg(test)]
mod tests;
