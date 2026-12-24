//! The sequence header of crafted streams (5.5), written field by field from what a test
//! asks for.

use super::bits::Writer;

/// `SELECT_SCREEN_CONTENT_TOOLS` and `SELECT_INTEGER_MV`.
const SELECT: u8 = 2;

/// What a crafted sequence header says.
#[derive(Debug, Clone)]
pub(crate) struct Sequence {
    /// The largest frame's size.
    pub(crate) size: [usize; 2],
    pub(crate) bit_depth: u32,
    pub(crate) mono: bool,
    pub(crate) reduced_still_picture: bool,
    pub(crate) sb128: bool,
    pub(crate) filter_intra: bool,
    pub(crate) edge_filter: bool,
    /// `seq_force_screen_content_tools`: 0, 1, or 2 for each frame to choose.
    pub(crate) screen_content: u8,
    /// `OrderHintBits`, 0 for no order hints.
    pub(crate) order_hint_bits: u32,
    pub(crate) superres: bool,
    pub(crate) cdef: bool,
    pub(crate) restoration: bool,
    pub(crate) separate_uv_delta_q: bool,
    pub(crate) film_grain: bool,
    /// `enable_interintra_compound`, `enable_masked_compound`, `enable_warped_motion`,
    /// `enable_dual_filter`, `enable_jnt_comp` and `enable_ref_frame_mvs`.
    pub(crate) interintra: bool,
    pub(crate) masked_compound: bool,
    pub(crate) warped_motion: bool,
    pub(crate) dual_filter: bool,
    pub(crate) jnt_comp: bool,
    pub(crate) ref_frame_mvs: bool,
    /// With `frame_id_numbers_present_flag`: `delta_frame_id_length_minus_2` and
    /// `additional_frame_id_length_minus_1`.
    pub(crate) frame_ids: Option<[u8; 2]>,
    /// Whether the stream has two temporal layers and two operating points: every layer,
    /// then the lower one alone.
    pub(crate) layers: bool,
}

impl Sequence {
    /// The bits a frame size takes, less one.
    /// How many bits a frame's ID takes, and the difference from a reference frame's, in a
    /// stream with frame IDs.
    pub(crate) fn id_bits(&self) -> Option<[u32; 2]> {
        let [delta, additional] = self.frame_ids?.map(u32::from);
        Some([delta + 2 + additional + 1, delta + 2])
    }

    pub(super) fn size_bits(&self) -> [u32; 2] {
        self.size
            .map(|s| (usize::BITS - (s - 1).leading_zeros()).max(1) - 1)
    }

    /// The payload of the sequence header OBU.
    pub(crate) fn write(&self) -> Vec<u8> {
        let mut w = Writer::default();
        // seq_profile 0, still_picture, reduced_still_picture_header.
        w.f(0, 3)
            .flag(self.reduced_still_picture)
            .flag(self.reduced_still_picture);
        if self.reduced_still_picture {
            w.f(8, 5);
        } else {
            // No timing info, no display delay; each operating point at level 5.1 and the
            // main tier.
            w.f(0, 1).f(0, 1);
            if self.layers {
                // Temporal layers 0 and 1 of spatial layer 0, then temporal layer 0 alone.
                w.f(1, 5).f(0x103, 12).f(13, 5).f(0, 1);
                w.f(0x101, 12).f(13, 5).f(0, 1);
            } else {
                w.f(0, 5).f(0, 12).f(13, 5).f(0, 1);
            }
        }
        let [wb, hb] = self.size_bits();
        w.f(u64::from(wb), 4).f(u64::from(hb), 4);
        w.f(self.size[0] as u64 - 1, wb + 1)
            .f(self.size[1] as u64 - 1, hb + 1);
        if !self.reduced_still_picture {
            w.flag(self.frame_ids.is_some());
            if let Some([delta, additional]) = self.frame_ids {
                w.f(u64::from(delta), 4).f(u64::from(additional), 3);
            }
        }
        w.flag(self.sb128)
            .flag(self.filter_intra)
            .flag(self.edge_filter);
        if !self.reduced_still_picture {
            w.flag(self.interintra).flag(self.masked_compound);
            w.flag(self.warped_motion).flag(self.dual_filter);
            w.flag(self.order_hint_bits > 0);
            if self.order_hint_bits > 0 {
                w.flag(self.jnt_comp).flag(self.ref_frame_mvs);
            }
            w.flag(self.screen_content == SELECT);
            if self.screen_content != SELECT {
                w.f(u64::from(self.screen_content), 1);
            }
            if self.screen_content > 0 {
                // seq_choose_integer_mv.
                w.flag(true);
            }
            if self.order_hint_bits > 0 {
                w.f(u64::from(self.order_hint_bits - 1), 3);
            }
        }
        w.flag(self.superres).flag(self.cdef).flag(self.restoration);
        w.flag(self.bit_depth == 10).flag(self.mono);
        // No colour description; studio range.
        w.flag(false).flag(false);
        if !self.mono {
            w.f(0, 2).flag(self.separate_uv_delta_q);
        }
        w.flag(self.film_grain);
        w.trailing();
        w.bytes().to_vec()
    }

    /// Whether frames choose `allow_screen_content_tools` themselves.
    pub(super) fn frames_choose_screen_content(&self) -> bool {
        self.reduced_still_picture || self.screen_content == SELECT
    }
}
