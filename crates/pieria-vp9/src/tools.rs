//! Which coding tools a stream reached, counted in debug builds only, so the tests can say
//! what the streams they decode cover. A release build counts nothing.

use pieria_headers::vp9::{FrameHeader, SWITCHABLE};

use crate::compressed::Modes;
use crate::grid::Grid;
use crate::tables::sizes::MODE2TXFM_MAP;
use crate::util::at;

macro_rules! tools {
    ($($(#[$meta:meta])* $name:ident,)*) => {
        /// A coding tool, or a case of one worth telling apart.
        #[doc(hidden)]
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Tool {
            $($(#[$meta])* $name,)*
        }

        impl Tool {
            /// Every tool.
            pub const ALL: &'static [Tool] = &[$(Tool::$name,)*];
        }
    };
}

tools! {
    /// Kinds of frame.
    KeyFrame,
    InterFrame,
    IntraOnlyFrame,
    HiddenFrame,
    ShownAgain,
    ErrorResilient,
    FrameParallel,
    /// The frame contexts: one reset alone, all reset by a frame that isn't a key frame, a
    /// context other than the first, probabilities adapted, and not saved.
    ResetOneContext,
    ResetAllContexts,
    OtherContext,
    Adapted,
    ContextNotSaved,
    /// Motion vectors predicted from the frame before.
    PreviousMvs,
    /// A frame of another size than the one before it without being a key frame, and a
    /// reference frame of another size than the frame.
    SizeChanged,
    ScaledReference,
    Lossless,
    Bits8,
    Bits10,
    Bits12,
    TileColumns,
    TileRows,
    /// The loop filter: off, with deltas, with deltas coded, and sharpened.
    FilterOff,
    FilterDeltas,
    FilterDeltasCoded,
    Sharpness,
    /// Segments: used, their map coded, coded against the map before, taken from the map
    /// before, and each feature; values that aren't differences.
    Segments,
    SegmentMap,
    SegmentMapTemporal,
    SegmentMapKept,
    SegmentQuantizer,
    SegmentFilter,
    SegmentReference,
    SegmentSkip,
    SegmentAbsolute,
    SwitchableFilter,
    HighPrecisionMv,
    CompoundOnly,
    CompoundChosen,
    SignBias,
    /// Transform sizes chosen by block, and quantizer differences between planes.
    TxSelect,
    QuantizerDeltas,
    /// 8x8 blocks of each block size.
    Block4x4,
    Block4x8,
    Block8x4,
    Block8x8,
    Block8x16,
    Block16x8,
    Block16x16,
    Block16x32,
    Block32x16,
    Block32x32,
    Block32x64,
    Block64x32,
    Block64x64,
    /// 8x8 blocks of each intra mode, in luma.
    IntraDc,
    IntraV,
    IntraH,
    IntraD45,
    IntraD135,
    IntraD117,
    IntraD153,
    IntraD207,
    IntraD63,
    IntraTm,
    /// Intra blocks in an inter frame.
    IntraInInter,
    /// 8x8 blocks of each inter mode and each filter.
    Nearest,
    Near,
    Zero,
    New,
    FilterRegular,
    FilterSmooth,
    FilterSharp,
    FilterBilinear,
    /// 8x8 blocks predicted from two frames, from a frame of another size, and from each
    /// reference frame.
    Compound,
    Scaled,
    FromLast,
    FromGolden,
    FromAltref,
    /// 8x8 blocks of each transform size, of each transform type in luma, and skipped.
    Tx4,
    Tx8,
    Tx16,
    Tx32,
    DctDct,
    AdstDct,
    DctAdst,
    AdstAdst,
    Skipped,
}

/// The tools from `first`, by a number counted from it.
fn nth(first: Tool, n: usize) -> Tool {
    at_tool(first as usize + n)
}

fn at_tool(i: usize) -> Tool {
    Tool::ALL.get(i).copied().unwrap_or(Tool::KeyFrame)
}

/// The counts.
#[derive(Debug, Clone, Default)]
pub(crate) struct Tools {
    #[cfg(debug_assertions)]
    counts: Vec<u64>,
}

impl Tools {
    /// Counts one use of `tool`.
    #[inline(always)]
    pub(crate) fn hit(&mut self, tool: Tool) {
        #[cfg(debug_assertions)]
        {
            if self.counts.is_empty() {
                self.counts = vec![0; Tool::ALL.len()];
            }
            if let Some(c) = self.counts.get_mut(tool as usize) {
                *c += 1;
            }
        }
        #[cfg(not(debug_assertions))]
        let _ = tool;
    }

    /// Counts one use of `tool` if `when`.
    #[inline(always)]
    pub(crate) fn hit_if(&mut self, when: bool, tool: Tool) {
        if when {
            self.hit(tool);
        }
    }

    /// How often `tool` was used.
    pub(crate) fn count(&self, tool: Tool) -> u64 {
        #[cfg(debug_assertions)]
        {
            self.counts.get(tool as usize).copied().unwrap_or(0)
        }
        #[cfg(not(debug_assertions))]
        {
            let _ = tool;
            0
        }
    }

    /// Counts what the headers of a frame say it uses.
    pub(crate) fn frame(&mut self, h: &FrameHeader, modes: Modes) {
        if !cfg!(debug_assertions) {
            return;
        }
        self.hit(match (h.key_frame, h.intra_only) {
            (true, _) => Tool::KeyFrame,
            (false, true) => Tool::IntraOnlyFrame,
            (false, false) => Tool::InterFrame,
        });
        self.hit_if(!h.show_frame, Tool::HiddenFrame);
        self.hit_if(h.error_resilient_mode, Tool::ErrorResilient);
        self.hit_if(
            h.frame_parallel_decoding_mode && !h.error_resilient_mode,
            Tool::FrameParallel,
        );
        let resets = h.intra_only && !h.error_resilient_mode;
        self.hit_if(resets && h.reset_frame_context == 2, Tool::ResetOneContext);
        self.hit_if(resets && h.reset_frame_context == 3, Tool::ResetAllContexts);
        self.hit_if(h.frame_context_idx != 0, Tool::OtherContext);
        self.hit_if(
            !h.error_resilient_mode && !h.frame_parallel_decoding_mode,
            Tool::Adapted,
        );
        self.hit_if(!h.refresh_frame_context, Tool::ContextNotSaved);
        self.hit_if(h.quantization.lossless(), Tool::Lossless);
        self.hit(nth(
            Tool::Bits8,
            usize::from(h.color.bit_depth.saturating_sub(8) / 2),
        ));
        self.hit_if(h.tile_cols_log2 > 0, Tool::TileColumns);
        self.hit_if(h.tile_rows_log2 > 0, Tool::TileRows);
        let lf = &h.loop_filter;
        self.hit_if(lf.level == 0, Tool::FilterOff);
        self.hit_if(lf.delta_enabled, Tool::FilterDeltas);
        self.hit_if(lf.delta_update, Tool::FilterDeltasCoded);
        self.hit_if(lf.sharpness > 0 && lf.level > 0, Tool::Sharpness);
        let seg = &h.segmentation;
        self.hit_if(seg.enabled, Tool::Segments);
        self.hit_if(seg.update_map, Tool::SegmentMap);
        self.hit_if(
            seg.update_map && seg.temporal_update && !h.intra(),
            Tool::SegmentMapTemporal,
        );
        self.hit_if(
            seg.enabled && !seg.update_map && !h.intra(),
            Tool::SegmentMapKept,
        );
        for feature in 0..4 {
            let used = seg.enabled && seg.feature_enabled.iter().any(|f| at(f, feature));
            self.hit_if(used, nth(Tool::SegmentQuantizer, feature));
        }
        self.hit_if(
            seg.enabled && seg.abs_or_delta_update,
            Tool::SegmentAbsolute,
        );
        self.hit_if(h.interpolation_filter == SWITCHABLE, Tool::SwitchableFilter);
        self.hit_if(h.allow_high_precision_mv, Tool::HighPrecisionMv);
        self.hit_if(modes.reference_mode == 1, Tool::CompoundOnly);
        self.hit_if(modes.reference_mode == 2, Tool::CompoundChosen);
        self.hit_if(h.ref_frame_sign_bias.contains(&true), Tool::SignBias);
        self.hit_if(modes.tx_mode == 4, Tool::TxSelect);
        let q = &h.quantization;
        let deltas = q.delta_q_y_dc != 0 || q.delta_q_uv_dc != 0 || q.delta_q_uv_ac != 0;
        self.hit_if(deltas, Tool::QuantizerDeltas);
    }

    /// Counts what the blocks of a frame use; `scaled` says which of its reference frames
    /// are of another size.
    pub(crate) fn blocks(&mut self, h: &FrameHeader, grid: &Grid, scaled: [bool; 3]) {
        if !cfg!(debug_assertions) {
            return;
        }
        self.hit_if(scaled.contains(&true), Tool::ScaledReference);
        for mi in grid.columns.iter().flat_map(|c| &c.cells) {
            self.hit(nth(Tool::Block4x4, usize::from(mi.size)));
            self.hit(nth(Tool::Tx4, usize::from(mi.tx_size)));
            self.hit_if(mi.skip, Tool::Skipped);
            if !mi.is_inter() {
                self.hit(nth(Tool::IntraDc, usize::from(mi.y_mode)));
                self.hit_if(!h.intra(), Tool::IntraInInter);
                let tx_type = if mi.tx_size == 3 || h.quantization.lossless() {
                    0
                } else {
                    at(&MODE2TXFM_MAP, usize::from(mi.y_mode))
                };
                self.hit_if(!mi.skip, nth(Tool::DctDct, usize::from(tx_type)));
                continue;
            }
            self.hit(nth(
                Tool::Nearest,
                usize::from(mi.y_mode.saturating_sub(10)),
            ));
            self.hit(nth(Tool::FilterRegular, usize::from(mi.interp_filter)));
            self.hit_if(mi.ref_frame[1] > 0, Tool::Compound);
            for reference in mi.ref_frame {
                if reference > 0 {
                    self.hit(nth(Tool::FromLast, reference as usize - 1));
                    self.hit_if(at(&scaled, reference as usize - 1), Tool::Scaled);
                }
            }
        }
    }
}
