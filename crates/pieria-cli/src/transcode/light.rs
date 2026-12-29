//! The light of HDR10 as the containers `pieria transcode` writes give it: MP4's boxes and
//! Matroska's `Colour`.

use pieria_fmp4::ExtraBox;
use pieria_hevcenc::{Described, Mastering};

/// `described`'s `mdcv` and `clli` boxes, for a video sample entry: each holds what the SEI message
/// of its name does (`docs/observations/mp4-to-matroska.md`).
pub(super) fn boxes(described: &Described) -> impl Iterator<Item = ExtraBox> {
    let mastering = described.mastering.map(|m| (*b"mdcv", m.payload()));
    let content = described.content_light;
    let content = content.map(|c| (*b"clli", c.map(u16::to_be_bytes).concat()));
    let boxes = mastering.into_iter().chain(content);
    boxes.map(|(kind, body)| ExtraBox { kind, body })
}

/// Gives `colour` the light `described` has and it lacks (RFC 9559, 5.1.4.1.28.25 to 5.1.4.1.28.40).
pub(super) fn fill(colour: &mut pieria_mkv::Colour, described: &Described) {
    if colour.mastering.is_none() {
        colour.mastering = described.mastering.map(matroska);
    }
    if let (None, None, Some([cll, fall])) =
        (colour.max_cll, colour.max_fall, described.content_light)
    {
        colour.max_cll = Some(cll.into());
        colour.max_fall = Some(fall.into());
    }
}

/// `display` as Matroska gives it, in fractions and cd/m2.
fn matroska(display: Mastering) -> pieria_mkv::Mastering {
    let place = |[x, y]: [u16; 2]| [x, y].map(|v| Some(f64::from(v) / 50_000.0));
    let [green, blue, red] = display.primaries.map(place);
    let white = place(display.white);
    let [max, min] = display.luminance.map(|v| Some(f64::from(v) / 10_000.0));
    pieria_mkv::Mastering {
        red_x: red[0],
        red_y: red[1],
        green_x: green[0],
        green_y: green[1],
        blue_x: blue[0],
        blue_y: blue[1],
        white_x: white[0],
        white_y: white[1],
        luminance_max: max,
        luminance_min: min,
    }
}

#[cfg(test)]
mod tests;
