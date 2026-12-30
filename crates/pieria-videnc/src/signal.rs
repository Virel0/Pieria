//! What a stream says of its samples in the usability information of its sequence parameter set,
//! which H.264 (E.1.1) and H.265 (E.2.1) write alike.

use crate::bits::BitWriter;

/// `video_format`'s "unspecified video format".
const UNSPECIFIED: u32 = 5;

/// The colours of 4:2:0 pictures and where their chroma lies: neither changes how they are coded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Signal {
    /// ITU-T H.273's codes for their colour primaries, transfer characteristics and matrix
    /// coefficients, each 2 where it isn't known. A matrix of 0 isn't for 4:2:0.
    pub colour: Option<[u8; 3]>,
    /// Whether samples use the full range of their values.
    pub full_range: bool,
    /// Where chroma samples lie, as `chroma_sample_loc_type_top_field` says it, 0 to 5: decoders
    /// take none for 0.
    pub siting: Option<u8>,
}

impl Signal {
    /// Whether the syntax has a place for all of it.
    pub fn fits(&self) -> bool {
        let rgb = self.colour.is_some_and(|[.., matrix]| matrix == 0);
        !rgb && self.siting.is_none_or(|siting| siting <= 5)
    }

    /// The video signal's type and chroma's place, as `vui_parameters( )` has them.
    pub fn write(&self, w: &mut BitWriter) {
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
}
