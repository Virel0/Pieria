//! An audio stream's details from its codec's own headers: AAC's AudioSpecificConfig, AC-3 and
//! E-AC-3 frames or MP4's `dac3` and `dec3`, DTS frames with their DTS-HD substream, DTS-UHD's
//! `udts`, TrueHD's major sync, Opus's identification header or `dOps`, Vorbis's identification
//! header, and FLAC's STREAMINFO however it's carried. What a codec's headers don't give comes from the container.

use pieria_headers::{aac, ac3, dts, dts_uhd, eac3, flac, lpcm_bluray, opus, truehd, vorbis};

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
        (Codec::Pcm, Setup::BluRayLpcm(d)) => lpcm_bluray_details(d),
        (Codec::Ac3, Setup::Dac3(d)) => dac3_details(d).or_else(|| frame.and_then(dolby)),
        (Codec::Eac3, Setup::Dec3(d)) => dec3_details(d).or_else(|| frame.and_then(dolby)),
        (Codec::Ac3 | Codec::Eac3, _) => frame.and_then(dolby),
        (Codec::Dts, _) => frame.and_then(dts_details),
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
    // Without a signal in the config, a stream may still carry SBR in its frames alone.
    let sbr = c
        .sbr
        .or_else(|| aac::sbr_in_frames(c.channels?, frames.iter().copied()));
    aac_audio(
        c.object_type,
        c.sample_rate,
        c.channels,
        sbr,
        c.sbr_sample_rate,
        c.ps,
    )
}

/// AAC from ADTS frames: the header describes only the core, and the frames' raw data tells
/// whether SBR is there.
fn adts_details(frames: &[&[u8]]) -> Option<Audio> {
    let h = aac::parse_adts(frames.first()?).ok()?;
    let raw = frames.iter().filter_map(|f| {
        let h = aac::parse_adts(f).ok()?;
        f.get(h.header_size..h.frame_length)
    });
    let sbr = h.channels.and_then(|ch| aac::sbr_in_frames(ch, raw));
    aac_audio(h.object_type, h.sample_rate, h.channels, sbr, None, false)
}

/// AAC's details from its object type, core and SBR, signalled or found in its frames.
/// - With SBR the output rate is the signalled one, else twice the core's for cores up to
///   24 kHz, as in every such file observed; above that it isn't told.
/// - A mono core with SBR may carry parametric stereo without signalling it, as one observed
///   file did, so unless the config signals it, the profile and channels aren't told.
/// - Without knowing about SBR, only a count of two channels or more is told, as only a mono
///   core can become stereo.
fn aac_audio(
    object_type: u8,
    core_rate: u32,
    core_channels: Option<u8>,
    sbr: Option<bool>,
    sbr_rate: Option<u32>,
    ps: bool,
) -> Option<Audio> {
    let output_rate = sbr_rate.or((core_rate <= 24_000).then(|| core_rate.saturating_mul(2)));
    let channels = core_channels.map(u32::from);
    let (profile, sample_rate, channels) = match (object_type, sbr, ps) {
        (2, Some(true), true) => (Some(AudioProfile::HeAacV2), output_rate, Some(2)),
        (2, Some(true), false) if core_channels == Some(1) => (None, output_rate, None),
        (2, Some(true), false) => (Some(AudioProfile::HeAac), output_rate, channels),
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
