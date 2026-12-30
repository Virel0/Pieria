//! What a stream says of its samples in the usability information of its sequence parameter set,
//! which H.264 (E.1.1) and H.265 (E.2.1) write alike.

use std::ops::Range;

use crate::bits::{BitWriter, escaped};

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

    /// The sequence parameter set of NAL unit header `header` and payload `rbsp`, which another
    /// encoder wrote, saying this of its samples: in place of the bits `fields` says it in now, or
    /// where it has no usability information in one that says nothing else. `present` is the bit of
    /// its `vui_parameters_present_flag`, and `flags` the ones that end the codec's
    /// `vui_parameters( )` after these fields, each saying something is absent.
    pub fn put(
        &self,
        (header, rbsp): (&[u8], &[u8]),
        (present, fields): (u64, Option<Range<u64>>),
        flags: u32,
    ) -> Vec<u8> {
        let bit = |at: u64| {
            let byte = usize::try_from(at / 8).ok().and_then(|i| rbsp.get(i));
            byte.is_some_and(|b| b & (0x80 >> (at % 8)) != 0)
        };
        let mut w = BitWriter::default();
        let rest = match fields {
            Some(fields) => {
                (0..fields.start).for_each(|at| w.flag(bit(at)));
                self.write(&mut w);
                fields.end
            }
            None => {
                (0..present).for_each(|at| w.flag(bit(at)));
                w.flag(true);
                // Neither the pixels' shape nor overscan.
                w.u(2, 0);
                self.write(&mut w);
                w.u(flags, 0);
                present + 1
            }
        };
        // The payload ends with its last bit that is set.
        let bits = 8 * rbsp.len() as u64;
        let end = (rest..bits).rev().find(|&at| bit(at)).unwrap_or(rest);
        (rest..end).for_each(|at| w.flag(bit(at)));
        let mut out = header.to_vec();
        escaped(&mut out, &w.trailing());
        out
    }
}
