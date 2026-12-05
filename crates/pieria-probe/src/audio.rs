//! An audio stream's details from its codec's own headers: AAC's AudioSpecificConfig, AC-3 and
//! E-AC-3 frames, DTS frames with their DTS-HD substream, TrueHD's major sync, Opus's
//! identification header and FLAC's STREAMINFO. What a codec's headers don't give comes from the
//! container.

use pieria_headers::{aac, dts, eac3, flac, opus, truehd};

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

/// The details of an audio stream of `codec`, from its setup data `private`, its first `frame`
/// if the codec keeps its description there, and what the container says.
pub(crate) fn audio(codec: &Codec, private: &[u8], frame: Option<&[u8]>, c: Container) -> Audio {
    let from_codec = match codec {
        Codec::Aac => aac_details(private),
        Codec::Ac3 | Codec::Eac3 => frame.and_then(dolby),
        Codec::Dts => frame.and_then(dts_details),
        Codec::TrueHd => frame.and_then(truehd_details),
        Codec::Opus => opus_details(private),
        Codec::Flac => flac_details(private),
        _ => None,
    };
    let mut a = from_codec.unwrap_or(Audio {
        sample_rate: None,
        channels: None,
        speakers: None,
        bit_depth: None,
        profile: None,
        atmos: None,
        dts_x: None,
    });
    a.sample_rate = a.sample_rate.or(c.sample_rate);
    a.channels = a.channels.or(c.channels);
    // Lossy codecs have no bit depth, whatever the container's field says.
    if matches!(
        codec,
        Codec::Pcm | Codec::Flac | Codec::Alac | Codec::TrueHd | Codec::Dts
    ) {
        a.bit_depth = a.bit_depth.or(c.bit_depth);
    }
    if a.atmos.is_none() && !matches!(codec, Codec::TrueHd | Codec::Eac3 | Codec::Other(_)) {
        a.atmos = Some(false);
    }
    a
}

fn aac_details(private: &[u8]) -> Option<Audio> {
    let c = aac::parse_audio_specific_config(private).ok()?;
    let profile = match (c.object_type, c.sbr_sample_rate, c.ps) {
        (2, Some(_), true) => AudioProfile::HeAacV2,
        (2, Some(_), false) => AudioProfile::HeAac,
        (2, None, _) => AudioProfile::AacLc,
        (23, ..) => AudioProfile::AacLd,
        (39, ..) => AudioProfile::AacEld,
        _ => return None,
    };
    Some(Audio {
        sample_rate: Some(c.sbr_sample_rate.unwrap_or(c.sample_rate)),
        channels: if c.ps {
            Some(2)
        } else {
            c.channels.map(u32::from)
        },
        speakers: None,
        bit_depth: None,
        profile: Some(profile),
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
        atmos,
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
        atmos: sync.atmos,
        dts_x: None,
    })
}

fn opus_details(private: &[u8]) -> Option<Audio> {
    let h = opus::parse_opus_head(private).ok()?;
    let speakers = (h.mapping_family <= 1)
        .then(|| speakers::from_xiph(h.channels.into()))
        .flatten();
    Some(Audio {
        sample_rate: Some(48_000),
        channels: Some(h.channels.into()),
        speakers,
        bit_depth: None,
        profile: None,
        atmos: Some(false),
        dts_x: None,
    })
}

fn flac_details(private: &[u8]) -> Option<Audio> {
    let s = flac::parse_header(private).ok()?;
    Some(Audio {
        sample_rate: Some(s.sample_rate),
        channels: Some(s.channels.into()),
        speakers: speakers::from_xiph(s.channels.into()),
        bit_depth: Some(s.bits_per_sample),
        profile: None,
        atmos: Some(false),
        dts_x: None,
    })
}
