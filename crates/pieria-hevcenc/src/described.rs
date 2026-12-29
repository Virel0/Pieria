//! What a stream says of its pictures' samples: video usability information (ITU-T H.265,
//! E.2.1 and E.3.1) and the SEI messages of HDR10 (D.2.28, D.2.35, D.3.28 and D.3.35).

use pieria_core::Error;
use pieria_videnc::bits::{BitWriter, unit};

/// The SEI payload types of a mastering display colour volume and a content light level.
const MASTERING_DISPLAY: u8 = 137;
const CONTENT_LIGHT: u8 = 144;
/// The type of a NAL unit of SEI messages that comes before the picture's slices.
const PREFIX_SEI: u8 = 39;
/// `video_format`: unspecified.
const UNSPECIFIED: u32 = 5;

/// What a stream says of its pictures' samples, none of which changes how they are coded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Described {
    /// ITU-T H.273's codes for their colour primaries, transfer characteristics and matrix
    /// coefficients, each 2 where it isn't known. A matrix of 0 isn't for 4:2:0.
    pub colour: Option<[u8; 3]>,
    /// Whether samples use the full range of their values.
    pub full_range: bool,
    /// Where chroma samples lie, as `chroma_sample_loc_type_top_field` says it, 0 to 5: decoders
    /// take none for 0.
    pub siting: Option<u8>,
    /// The display they were mastered on.
    pub mastering: Option<Mastering>,
    /// The brightest pixel's light and the brightest picture's average, in cd/m2, 0 where it isn't
    /// known (MaxCLL and MaxFALL).
    pub content_light: Option<[u16; 2]>,
}

/// A mastering display.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mastering {
    /// The x and y chromaticities of its green, blue and red primaries, in steps of 0.00002.
    pub primaries: [[u16; 2]; 3],
    /// Those of its white.
    pub white: [u16; 2],
    /// The most and the least light it shows, in 0.0001 cd/m2.
    pub luminance: [u32; 2],
}

impl Described {
    /// Refuses codes the syntax has no place for.
    pub(crate) fn check(&self) -> Result<(), Error> {
        let rgb = self.colour.is_some_and(|[.., matrix]| matrix == 0);
        if rgb || self.siting.is_some_and(|siting| siting > 5) {
            return Err(Error::Invalid {
                at: 0,
                what: "a matrix 4:2:0 pictures don't have, or no place for chroma",
            });
        }
        Ok(())
    }

    /// The video signal's type and chroma's place, as `vui_parameters( )` has them.
    pub(crate) fn signal(&self, w: &mut BitWriter) {
        let typed = self.colour.is_some() || self.full_range;
        w.flag(typed);
        if typed {
            w.u(3, UNSPECIFIED);
            w.flag(self.full_range);
            w.flag(self.colour.is_some());
            for code in self.colour.into_iter().flatten() {
                w.u(8, u32::from(code));
            }
        }
        w.flag(self.siting.is_some());
        if let Some(siting) = self.siting {
            // The top field's and the bottom's.
            w.ue(u32::from(siting));
            w.ue(u32::from(siting));
        }
    }

    /// Adds to `out` a NAL unit for each SEI message, which a key picture has after its parameter
    /// sets: each holds until the next one's (D.3.28, D.3.35).
    pub(crate) fn messages(&self, out: &mut Vec<u8>) {
        if let Some(display) = self.mastering {
            let mut payload = Vec::with_capacity(24);
            for value in display
                .primaries
                .into_iter()
                .chain([display.white])
                .flatten()
            {
                payload.extend_from_slice(&value.to_be_bytes());
            }
            for value in display.luminance {
                payload.extend_from_slice(&value.to_be_bytes());
            }
            message(out, MASTERING_DISPLAY, &payload);
        }
        if let Some(light) = self.content_light {
            message(
                out,
                CONTENT_LIGHT,
                light.map(u16::to_be_bytes).as_flattened(),
            );
        }
    }
}

/// Adds an SEI message of type `kind` to `out` in a NAL unit of its own. Its `payload` is shorter
/// than 255 bytes.
fn message(out: &mut Vec<u8>, kind: u8, payload: &[u8]) {
    let mut rbsp = vec![kind, payload.len() as u8];
    rbsp.extend_from_slice(payload);
    rbsp.push(0x80);
    unit(out, &[PREFIX_SEI << 1, 1], &rbsp);
}
