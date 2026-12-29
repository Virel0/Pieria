//! An audio stream's details from its codec's own headers: AAC's AudioSpecificConfig, AC-3 and
//! E-AC-3 frames or MP4's `dac3` and `dec3`, DTS frames with their DTS-HD substream, DTS-UHD's
//! `udts`, TrueHD's major sync, Opus's identification header or `dOps`, Vorbis's identification
//! header, ALAC's cookie and FLAC's STREAMINFO however they're carried.
//! What a codec's headers don't give comes from the container.

use pieria_headers::{ac3, dts, dts_uhd, eac3, flac, lpcm_bluray, lpcm_dvd, opus, truehd, vorbis};

use crate::Codec;
use crate::report::{Audio, AudioProfile};
use crate::speakers;

mod mpeg4;

use mpeg4::{aac_details, adts_details, latm_details};
#[cfg(test)]
use pieria_headers::aac;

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
    /// The ALAC setup parsed from the container's cookie.
    Alac(pieria_alac::Config),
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
    /// The header before a DVD LPCM packet's samples, and what follows it.
    DvdLpcm(&'a [u8]),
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
        (Codec::Pcm, Setup::DvdLpcm(d)) => lpcm_dvd_details(d),
        (Codec::Ac3, Setup::Dac3(d)) => dac3_details(d).or_else(|| frame.and_then(dolby)),
        (Codec::Eac3, Setup::Dec3(d)) => dec3_details(d).or_else(|| frame.and_then(dolby)),
        (Codec::Ac3 | Codec::Eac3, _) => frame.and_then(dolby),
        (Codec::Dts, _) => frame.and_then(dts_details),
        (Codec::Mp1 | Codec::Mp2 | Codec::Mp3, _) => frame.and_then(mpeg_details),
        (Codec::DtsUhd, Setup::Udts(d)) => udts_details(d),
        (Codec::TrueHd, _) => frames.iter().find_map(|frame| truehd_details(frame)),
        (Codec::Alac, Setup::Alac(c)) => Some(alac_details(c)),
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
        Codec::Pcm
            | Codec::Flac
            | Codec::Alac
            | Codec::WavPack
            | Codec::Ape
            | Codec::TrueHd
            | Codec::Dts
    ) {
        a.bit_depth = a.bit_depth.or(c.bit_depth);
    }
    if a.atmos.is_none() && !matches!(codec, Codec::TrueHd | Codec::Eac3 | Codec::Other(_)) {
        a.atmos = Some(false);
    }
    a
}

fn alac_details(config: pieria_alac::Config) -> Audio {
    let order = speakers::alac_order(config.channels).filter(|_| config.default_order());
    Audio {
        sample_rate: Some(config.sample_rate),
        channels: Some(u32::from(config.channels)),
        speakers: order.map(|order| mask(order.iter().copied())),
        bit_depth: Some(config.bit_depth),
        profile: None,
        encoder_delay: None,
        atmos: Some(false),
        dts_x: None,
    }
}

/// Blu-ray's LPCM, from the header before its samples, its speakers by its channel code.
fn lpcm_bluray_details(packet: &[u8]) -> Option<Audio> {
    let h = lpcm_bluray::parse_header(packet).ok()?;
    Some(Audio {
        sample_rate: Some(h.sample_rate),
        channels: Some(u32::from(h.channels)),
        speakers: speakers::blu_ray(h.channel_code).map(|order| mask(order.iter().copied())),
        bit_depth: Some(h.bits),
        profile: None,
        encoder_delay: None,
        atmos: Some(false),
        dts_x: None,
    })
}

/// DVD's LPCM, from the header before its samples.
fn lpcm_dvd_details(packet: &[u8]) -> Option<Audio> {
    let h = lpcm_dvd::parse_header(packet).ok()?;
    let channels = u32::from(h.channels);
    Some(Audio {
        sample_rate: Some(h.sample_rate),
        channels: Some(channels),
        speakers: speakers::dvd(channels),
        bit_depth: Some(h.bits),
        profile: None,
        encoder_delay: None,
        atmos: Some(false),
        dts_x: None,
    })
}

/// Speakers listed one a channel, as one mask.
fn mask(speakers: impl Iterator<Item = u32>) -> u32 {
    speakers.fold(0, |mask, s| mask | s)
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
    Some(dts_frame(&dts::describe(frame).ok()?))
}

/// XXCH, as [`dts::DtsCore::extension`] gives it.
const XXCH: u8 = 6;

/// A DTS frame already read from its raw, packed or wrapped representation.
pub(crate) fn dts_frame(f: &dts::DtsFrame) -> Audio {
    let profile = match f.kind() {
        dts::DtsKind::Core => AudioProfile::Dts,
        // An ES mastering flag alone does not add a discrete channel.
        dts::DtsKind::Es if f.core.is_some_and(|c| c.extension.is_none()) => AudioProfile::Dts,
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
        (None, Some(c)) => {
            let mask = speakers::from_dts_core(c);
            // XXCH adds channels the core's header doesn't count.
            let known = c.channels.filter(|_| c.extension != Some(XXCH));
            let count = mask.map(u32::count_ones).or(known);
            (Some(c.sample_rate), count, c.source_bits, mask)
        }
        (None, None) => (None, None, None, None),
    };
    Audio {
        sample_rate,
        channels,
        speakers,
        bit_depth,
        profile: Some(profile),
        encoder_delay: None,
        atmos: Some(false),
        dts_x,
    }
}

/// A PES packet may begin with dependent units. Decode just the first major-sync
/// unit for the speaker bed, leaving object metadata to the independent Atmos test.
/// If decoding fails the container can still supply the rate, channels and precision.
fn truehd_details(frame: &[u8]) -> Option<Audio> {
    let unit = truehd::access_units(frame)
        .map_while(Result::ok)
        .find(|u| u.get(4..8) == Some(&truehd::MAJOR_SYNC[..]))?;
    let sync = truehd::parse_major_sync(unit.get(4..)?).ok()?;
    let mut decoder = pieria_truehd::Decoder::new();
    let bed = decoder.decode(unit).ok().map(|(frame, _)| frame);
    Some(Audio {
        sample_rate: bed.as_ref().map(|f| f.block.sample_rate),
        channels: bed.as_ref().map(|f| u32::from(f.block.channels)),
        speakers: bed.as_ref().map(|f| {
            f.speakers
                .iter()
                .fold(0, |m, &s| m | speakers::from_truehd(s))
        }),
        bit_depth: bed.as_ref().map(|f| f.block.bits_per_sample),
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
