//! What the output says of its pictures: their colours, where chroma lies and, where they stay HDR, the light of HDR10, as the source says it.

use std::ops::ControlFlow;

use pieria_core::Limits;
use pieria_gpu::decode::Codec;
use pieria_headers::av1;
use pieria_headers::hdr::{self, ContentLight, HdrLight, Mastering};
pub(crate) use pieria_hevcenc::Described;
use pieria_remux::{Elementary, File};

use super::tagged;
use crate::gpu_decode::process::{Stream, Wanted};
use crate::transcode::video::Input;

/// The most packets read for what a stream says of itself: its first keyframe is among them, but
/// where a recording starts part way.
const MOST_PACKETS: usize = 16;

/// H.273's transfer characteristics of PQ and HLG.
const PQ: u8 = 16;
const HLG: u8 = 18;

/// What the output says of the pictures of `input`, processed as `processing` asks: their colours,
/// for its container ([`super::colour`]), and what the stream says itself, whichever encoder it is
/// from, with the light its container gives too.
pub(crate) fn said(
    input: &Input<'_>,
    details: &pieria_probe::Video,
    processing: &Wanted,
) -> (Option<([u8; 3], bool)>, Described) {
    let colour = super::colour(tagged(input, details).as_ref(), processing);
    (colour, described(input, details, processing, colour))
}

/// What the output says where the pictures of `input` are processed as `processing` asks and their
/// `colour` is what [`super::colour`] makes of it. It is read from the file's start, whatever segment
/// the run starts with, so that every run's segments go by the same parameter sets. What can't be
/// read is left unsaid: decoding says what is wrong with it.
fn described(
    input: &Input<'_>,
    details: &pieria_probe::Video,
    processing: &Wanted,
    colour: Option<([u8; 3], bool)>,
) -> Described {
    let source = tagged(input, details);
    let full_range = match colour {
        Some((_, full)) => full,
        None => source.and_then(|c| c.full_range) == Some(true),
    };
    let codes = colour.map(|(codes, _)| match codes {
        // R'G'B', which 4:2:0 pictures can't be.
        [primaries, transfer, 0] => [primaries, transfer, 2],
        codes => codes,
    });
    let said = Said::read(input);
    // Profile 5's pass puts chroma there too, whatever the base layer says of its own.
    #[cfg(feature = "dolby-vision-5")]
    let said = Said {
        siting: if processing.dolby_vision {
            0
        } else {
            said.siting
        },
        ..said
    };
    let mut described = Described {
        colour: codes,
        full_range,
        // Tone-mapped pictures have theirs at type 0, which decoders take where nothing is said.
        siting: Some(said.siting).filter(|s| (1..=5).contains(s) && processing.tonemap.is_none()),
        ..Described::default()
    };
    if matches!(codes, Some([_, PQ | HLG, _])) {
        let contained = contained(input.file, input.stream.id);
        described.mastering = (said.light.mastering.or(contained.mastering)).and_then(mastering);
        let content = said.light.content.or(contained.content);
        described.content_light = content.map(|c| [c.max_cll, c.max_fall]);
    }
    #[cfg(feature = "dolby-vision-5")]
    if processing.dolby_vision && processing.tonemap.is_none() {
        let display = said.display.and_then(super::profile_5::mastering);
        described.mastering = described.mastering.or(display);
    }
    described
}

/// What a stream's first units say.
#[derive(Default)]
struct Said {
    /// H.273's chroma sample location type.
    siting: u8,
    light: HdrLight,
    /// The display its first Dolby Vision RPU says it was mastered on.
    #[cfg(feature = "dolby-vision-5")]
    display: Option<pieria_dolby_vision::Mastering>,
}

impl Said {
    fn read(input: &Input<'_>) -> Self {
        let limits = Limits::default();
        let mut said = Self::default();
        if !matches!(input.codec, Codec::H264 | Codec::H265 | Codec::Av1) {
            return said;
        }
        let elementary = Elementary::read(input.source, input.file, input.stream, &limits);
        let Ok(elementary) = elementary else {
            return said;
        };
        let mut stream = Stream::default();
        let mut take = |unit: &[u8]| {
            stream.see(input.codec, unit, &limits);
            said.siting = stream.siting;
            let light = light(input.codec, unit);
            said.light.mastering = said.light.mastering.or(light.mastering);
            said.light.content = said.light.content.or(light.content);
            #[cfg(feature = "dolby-vision-5")]
            if input.codec == Codec::H265 && said.display.is_none() {
                said.display = super::profile_5::display(unit);
            }
        };
        elementary.config().iter().for_each(|unit| take(unit));
        let mut packets = 0;
        let (source, file) = (input.source, input.file);
        // Where the file stops reading, what came before it still holds.
        let _ = pieria_remux::each_packet(source, file, &input.tracks, None, &limits, |packet| {
            for unit in elementary.units(&packet.data).unwrap_or_default() {
                take(unit);
            }
            packets += 1;
            Ok(match packet.keyframe || packets == MOST_PACKETS {
                true => ControlFlow::Break(()),
                false => ControlFlow::Continue(()),
            })
        });
        said
    }
}

/// The light `unit`, of an H.264, H.265 or AV1 stream, gives. The primaries are H.265's, green, blue
/// and red.
fn light(codec: Codec, unit: &[u8]) -> HdrLight {
    let first = unit.first().copied().unwrap_or(0);
    match codec {
        Codec::H264 if first & 0x1F == 6 => hdr::sei_light(unit.get(1..).unwrap_or_default()),
        Codec::H265 if first >> 1 & 0x3F == 39 => hdr::sei_light(unit.get(2..).unwrap_or_default()),
        Codec::Av1 => {
            let mut all = HdrLight::default();
            for obu in av1::obus(unit).unwrap_or_default() {
                let own = hdr::av1_light(obu.obu_type, obu.payload);
                all.mastering = all.mastering.or(own.mastering.map(green_first));
                all.content = all.content.or(own.content);
            }
            all
        }
        _ => HdrLight::default(),
    }
}

/// `display`, its primaries given red first, as H.265 has them.
fn green_first(display: Mastering) -> Mastering {
    let [red, green, blue] = display.primaries;
    Mastering {
        primaries: [green, blue, red],
        ..display
    }
}

/// The light the container of `file` gives track `id`.
fn contained(file: &File<'_>, id: u64) -> HdrLight {
    let mut light = HdrLight::default();
    match file {
        File::Matroska(mkv) => {
            let track = mkv.tracks.iter().find(|t| t.number == id);
            let video = track.and_then(|t| t.video.as_ref());
            if let Some(colour) = video.and_then(|v| v.colour.as_ref()) {
                light.mastering = colour.mastering.as_ref().and_then(of_matroska);
                let value = |v: Option<u64>| v.and_then(|v| u16::try_from(v).ok());
                let [max_cll, max_fall] = [colour.max_cll, colour.max_fall].map(value);
                light.content = (max_cll.or(max_fall)).map(|_| ContentLight {
                    max_cll: max_cll.unwrap_or(0),
                    max_fall: max_fall.unwrap_or(0),
                });
            }
        }
        File::Mp4(movie) => {
            let track = movie.tracks.iter().find(|t| u64::from(t.id) == id);
            for atom in track
                .and_then(|t| t.entries.first())
                .iter()
                .flat_map(|e| &e.extra)
            {
                let kind = atom.kind.bytes();
                let own = hdr::mp4_light(kind, &atom.data);
                let display = own.mastering.map(|m| match &kind {
                    b"SmDm" => green_first(m),
                    _ => m,
                });
                light.mastering = light.mastering.or(display);
                light.content = light.content.or(own.content);
            }
        }
        File::Avi(..) | File::Asf(_) | File::Ts(_) | File::Ps(_) => {}
    }
    light
}

/// Matroska's mastering display, whose values are fractions and cd/m2, if it has all of them.
fn of_matroska(m: &pieria_mkv::Mastering) -> Option<Mastering> {
    let place = |x: Option<f64>, y: Option<f64>| {
        let steps = |v: f64| {
            (0.0..=1.0)
                .contains(&v)
                .then(|| (v * 50_000.0).round() as u16)
        };
        Some([steps(x?)?, steps(y?)?])
    };
    let light = |v: Option<f64>| {
        let steps = v? * 10_000.0;
        (0.0..=f64::from(u32::MAX))
            .contains(&steps)
            .then(|| steps.round() as u64)
    };
    Some(Mastering {
        primaries: [
            place(m.green_x, m.green_y)?,
            place(m.blue_x, m.blue_y)?,
            place(m.red_x, m.red_y)?,
        ],
        white: place(m.white_x, m.white_y)?,
        max_luminance: light(m.luminance_max)?,
        min_luminance: light(m.luminance_min)?,
    })
}

/// `display` for the encoder, unless it is brighter than the syntax can say.
fn mastering(display: Mastering) -> Option<pieria_hevcenc::Mastering> {
    let luminance = |v: u64| u32::try_from(v).ok();
    Some(pieria_hevcenc::Mastering {
        primaries: display.primaries,
        white: display.white,
        luminance: [
            luminance(display.max_luminance)?,
            luminance(display.min_luminance)?,
        ],
    })
}

#[cfg(test)]
mod tests;
