//! What a frame's tiles are decoded under ([`FrameCtx`]), and what is kept of each 4x4 block
//! of the frame for the blocks after it and for the loop filters ([`Mi`]).

use pieria_av1_tables::{AC_QLOOKUP, DC_QLOOKUP};
use pieria_headers::av1::{FrameHeader, SequenceHeader};

use crate::consts::seg;
use crate::util::at;

/// A motion vector: its row, then its column, in eighths of a sample.
pub(crate) type Mv = [i16; 2];

/// What the specification's per-block arrays hold for one 4x4 block (`MiSizes`, `YModes`,
/// `RefFrames` and the rest).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Mi {
    /// `MiSizes`.
    pub(crate) size: u8,
    /// `YModes`.
    pub(crate) y_mode: u8,
    /// `UVModes`.
    pub(crate) uv_mode: u8,
    /// `RefFrames`.
    pub(crate) ref_frame: [i8; 2],
    /// `Mvs`.
    pub(crate) mv: [Mv; 2],
    /// `IsInters`, `SkipModes` and `Skips`.
    pub(crate) is_inter: bool,
    pub(crate) skip_mode: bool,
    pub(crate) skip: bool,
    /// `InterTxSizes`.
    pub(crate) inter_tx_size: u8,
    /// `SegmentIds`.
    pub(crate) segment_id: u8,
    /// `PaletteSizes`, for luma and for chroma.
    pub(crate) palette_size: [u8; 2],
    /// `CompGroupIdxs` and `CompoundIdxs`.
    pub(crate) comp_group_idx: u8,
    pub(crate) compound_idx: u8,
    /// `InterpFilters`.
    pub(crate) interp_filter: [u8; 2],
    /// `DeltaLFs`.
    pub(crate) delta_lf: [i8; 4],
    /// `TxTypes`, of the luma transform block over this block.
    pub(crate) tx_type: u8,
    /// `LoopfilterTxSizes` of each plane. Unlike the rest, a chroma plane's entry is that of
    /// the chroma 4x4 block at this place counted in the plane's own blocks.
    pub(crate) lf_tx: [u8; 3],
}

/// What a frame's tiles are decoded under: its headers and what follows from them.
#[derive(Debug, Clone, Copy)]
pub(crate) struct FrameCtx<'a> {
    pub(crate) seq: &'a SequenceHeader,
    pub(crate) hdr: &'a FrameHeader,
    /// `BitDepth`.
    pub(crate) bit_depth: u32,
    /// `NumPlanes`.
    pub(crate) num_planes: usize,
    /// `subsampling_x` and `subsampling_y`, as shifts.
    pub(crate) sub_x: usize,
    pub(crate) sub_y: usize,
    /// `MiRows` and `MiCols`.
    pub(crate) mi_rows: usize,
    pub(crate) mi_cols: usize,
    /// The superblock size as a block size, and in 4x4 blocks.
    pub(crate) sb_size: usize,
    pub(crate) sb4: usize,
    /// `Quantizer_Matrix`, when the frame uses quantizer matrices.
    pub(crate) qmatrix: Option<&'a [u8]>,
}

impl FrameCtx<'_> {
    /// `seg_feature_active_idx( idx, feature )`.
    pub(crate) fn seg_feature(&self, segment: usize, feature: usize) -> bool {
        let s = &self.hdr.segmentation;
        s.segmentation_enabled
            && s.feature_enabled
                .get(segment)
                .is_some_and(|f| at(f, feature))
    }

    /// `FeatureData[ segment ][ feature ]`.
    pub(crate) fn seg_data(&self, segment: usize, feature: usize) -> i32 {
        let data = self.hdr.segmentation.feature_data.get(segment);
        i32::from(data.map_or(0, |f| at(f, feature)))
    }

    /// `get_qindex( ignoreDeltaQ, segmentId )` (7.12.2), `current` being `CurrentQIndex`.
    pub(crate) fn qindex(&self, ignore_delta: bool, segment: usize, current: i32) -> i32 {
        let base = i32::from(self.hdr.quantization.base_q_idx);
        let with_delta = !ignore_delta && self.hdr.delta_q_present;
        if self.seg_feature(segment, seg::ALT_Q) {
            let data = self.seg_data(segment, seg::ALT_Q);
            let q = if with_delta { current } else { base } + data;
            return q.clamp(0, 255);
        }
        if with_delta { current } else { base }
    }

    /// `LosslessArray[ segment ]`.
    pub(crate) fn lossless(&self, segment: usize) -> bool {
        at(&self.hdr.lossless_array, segment)
    }

    /// The shifts a plane is subsampled by, across and down.
    #[inline]
    pub(crate) fn sub(&self, plane: usize) -> (usize, usize) {
        if plane > 0 {
            (self.sub_x, self.sub_y)
        } else {
            (0, 0)
        }
    }

    /// `dc_q( b )`.
    pub(crate) fn dc_q(&self, b: i32) -> i32 {
        let row = ((self.bit_depth - 8) >> 1) as usize;
        i32::from(at(&DC_QLOOKUP, row * 256 + b.clamp(0, 255) as usize))
    }

    /// `ac_q( b )`.
    pub(crate) fn ac_q(&self, b: i32) -> i32 {
        let row = ((self.bit_depth - 8) >> 1) as usize;
        i32::from(at(&AC_QLOOKUP, row * 256 + b.clamp(0, 255) as usize))
    }

    /// `get_dc_quant( plane )` and `get_ac_quant( plane )` for a block of `segment` at
    /// `CurrentQIndex` `current`.
    pub(crate) fn quant(&self, plane: usize, segment: usize, current: i32) -> (i32, i32) {
        let q = &self.hdr.quantization;
        let index = self.qindex(false, segment, current);
        let (dc, ac) = match plane {
            0 => (q.delta_q_y_dc, 0),
            1 => (q.delta_q_u_dc, q.delta_q_u_ac),
            _ => (q.delta_q_v_dc, q.delta_q_v_ac),
        };
        (
            self.dc_q(index + i32::from(dc)),
            self.ac_q(index + i32::from(ac)),
        )
    }
}
