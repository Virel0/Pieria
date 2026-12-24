//! A crafted frame's uncompressed header (5.9.2), written field by field from what a test
//! asks for.

use super::bits::Writer;
use super::filters_out::FilterSpec;
use super::headers_out::Sequence;

/// A segment's features: the value of each enabled one (5.9.14).
pub(crate) type Features = [Option<i16>; 8];

/// What a crafted frame header says. The fields keep the specification's names.
#[derive(Debug, Clone, Default)]
pub(crate) struct FrameSpec {
    /// `frame_to_show_map_idx` of a header that only shows a frame decoded before.
    pub(crate) show_existing: Option<u8>,
    /// 0 for a key frame, 1 for an inter frame, 2 for an intra-only one, 3 for a switch
    /// frame.
    pub(crate) frame_type: u8,
    pub(crate) show_frame: bool,
    pub(crate) showable_frame: bool,
    pub(crate) error_resilient_mode: bool,
    pub(crate) disable_cdf_update: bool,
    pub(crate) allow_screen_content_tools: bool,
    pub(crate) order_hint: u32,
    pub(crate) refresh_frame_flags: u8,
    /// `RefOrderHint`, as the decoder has it when the frame comes.
    pub(crate) ref_order_hints: [u8; 8],
    /// The frame's size, if not the sequence's largest.
    pub(crate) size: Option<[usize; 2]>,
    pub(crate) render_size: Option<[usize; 2]>,
    pub(crate) disable_frame_end_update_cdf: bool,
    /// `TileColsLog2` and `TileRowsLog2` to ask for, evenly spaced, and which tile's CDFs
    /// are kept, as a fraction of the tiles in 256ths.
    pub(crate) tiles_log2: [u32; 2],
    pub(crate) context_tile: u32,
    pub(crate) base_q_idx: u8,
    /// `DeltaQYDc`, `DeltaQUDc`, `DeltaQUAc`, `DeltaQVDc` and `DeltaQVAc`.
    pub(crate) delta_q: [i8; 5],
    /// `qm_y`, `qm_u` and `qm_v`.
    pub(crate) qmatrix: Option<[u8; 3]>,
    pub(crate) segments: Option<[Features; 8]>,
    /// `delta_q_res`, and with it `delta_lf_res` and `delta_lf_multi`.
    pub(crate) delta_q_res: Option<u8>,
    pub(crate) delta_lf: Option<(u8, bool)>,
    /// The frame's filters, superres and film grain.
    pub(crate) filters: FilterSpec,
    pub(crate) tx_mode_select: bool,
    pub(crate) reduced_tx_set: bool,
    pub(crate) allow_intrabc: bool,
    /// What an inter frame says besides.
    pub(crate) inter: InterSpec,
    /// `current_frame_id`, and the ID of the frame in each reference slot, in a stream with
    /// frame IDs.
    pub(crate) frame_id: u32,
    pub(crate) slot_ids: [u32; 8],
}

/// The fields of an inter frame's header that an intra frame's lacks.
#[derive(Debug, Clone, Default)]
pub(crate) struct InterSpec {
    /// `primary_ref_frame`, 7 for none.
    pub(crate) primary_ref_frame: u8,
    pub(crate) ref_frame_idx: [u8; 7],
    pub(crate) force_integer_mv: bool,
    pub(crate) allow_high_precision_mv: bool,
    /// `interpolation_filter`, or none for each block to choose.
    pub(crate) interpolation_filter: Option<u8>,
    pub(crate) is_motion_mode_switchable: bool,
    pub(crate) use_ref_frame_mvs: bool,
    pub(crate) reference_select: bool,
    pub(crate) skip_mode_present: bool,
    pub(crate) allow_warped_motion: bool,
    /// `segmentation_update_map`, `segmentation_temporal_update` and
    /// `segmentation_update_data`, where the frame has a primary reference frame.
    pub(crate) segmentation_update: [bool; 3],
    /// For each reference frame, its global motion: 0 for none, 1 for a translation, 2 for
    /// a rotation and zoom, 3 for an affine model, and how its parameters are coded, as
    /// the number of times `subexp_more_bits` is set and the bits after, for each.
    pub(crate) global_motion: [(u8, [(u32, u32); 6]); 7],
}

/// `tile_log2( blkSize, target )`.
fn tile_log2(block: usize, target: usize) -> u32 {
    (0..).find(|&k| (block << k) >= target).unwrap_or(0)
}

impl FrameSpec {
    /// `FrameWidth` and `FrameHeight`: the size the frame is coded at.
    pub(crate) fn frame_size(&self, seq: &Sequence) -> [usize; 2] {
        let [width, height] = self.size.unwrap_or(seq.size);
        [self.filters.coded_width(width), height]
    }

    /// `CodedLossless`.
    fn coded_lossless(&self) -> bool {
        let segments = self.segments.unwrap_or_default();
        let lossless = |s: &Features| {
            (i32::from(self.base_q_idx) + i32::from(s[0].unwrap_or(0))).clamp(0, 255) == 0
        };
        self.delta_q == [0; 5] && segments.iter().all(lossless)
    }

    /// `tile_info( )` with evenly spaced tiles. Gives how many tiles there are.
    fn tile_info(&self, seq: &Sequence, w: &mut Writer) -> usize {
        let [width, height] = self.frame_size(seq);
        let mi = [2 * ((width + 7) >> 3), 2 * ((height + 7) >> 3)];
        let shift = if seq.sb128 { 5 } else { 4 };
        let sb = mi.map(|m| (m + (1 << shift) - 1) >> shift);
        let max_width_sb = 4096 >> (shift + 2);
        let max_area_sb = (4096 * 2304) >> (2 * (shift + 2));
        let min_cols = tile_log2(max_width_sb, sb[0]);
        let max_cols = tile_log2(1, sb[0].min(64));
        let max_rows = tile_log2(1, sb[1].min(64));
        let min_tiles = min_cols.max(tile_log2(max_area_sb, sb[0] * sb[1]));
        w.flag(true);
        let increments = |w: &mut Writer, min: u32, max: u32, wanted: u32| {
            let log2 = wanted.clamp(min, max);
            for _ in min..log2 {
                w.flag(true);
            }
            if log2 < max {
                w.flag(false);
            }
            log2
        };
        let cols_log2 = increments(w, min_cols, max_cols, self.tiles_log2[0]);
        let min_rows = min_tiles.saturating_sub(cols_log2);
        let rows_log2 = increments(w, min_rows, max_rows, self.tiles_log2[1]);
        let count = |sbs: usize, log2: u32| sbs.div_ceil((sbs + (1 << log2) - 1) >> log2);
        let tiles = count(sb[0], cols_log2) * count(sb[1], rows_log2);
        if cols_log2 > 0 || rows_log2 > 0 {
            let id = self.context_tile as usize * tiles / 256;
            // Tile sizes are written in 4 bytes.
            w.f(id as u64, cols_log2 + rows_log2).f(3, 2);
        }
        tiles
    }

    /// `quantization_params( )`.
    fn quantization(&self, seq: &Sequence, w: &mut Writer) {
        w.f(u64::from(self.base_q_idx), 8);
        let delta = |w: &mut Writer, d: i8| {
            w.flag(d != 0);
            if d != 0 {
                w.su(i64::from(d), 7);
            }
        };
        delta(w, self.delta_q[0]);
        if !seq.mono {
            let diff = seq.separate_uv_delta_q && self.delta_q[1..3] != self.delta_q[3..5];
            if seq.separate_uv_delta_q {
                w.flag(diff);
            }
            delta(w, self.delta_q[1]);
            delta(w, self.delta_q[2]);
            if diff {
                delta(w, self.delta_q[3]);
                delta(w, self.delta_q[4]);
            }
        }
        w.flag(self.qmatrix.is_some());
        if let Some([y, u, v]) = self.qmatrix {
            w.f(u64::from(y), 4).f(u64::from(u), 4);
            if seq.separate_uv_delta_q {
                w.f(u64::from(v), 4);
            }
        }
    }

    /// Whether the frame has a primary reference frame.
    fn has_primary(&self) -> bool {
        self.is_inter() && !self.error_resilient() && self.inter.primary_ref_frame != 7
    }

    /// Whether the header sends the segments' features: always without a primary reference
    /// frame.
    pub(crate) fn sends_segment_data(&self) -> bool {
        self.segments.is_some() && (!self.has_primary() || self.inter.segmentation_update[2])
    }

    /// `segmentation_params( )`.
    fn segmentation(&self, w: &mut Writer) {
        w.flag(self.segments.is_some());
        let Some(segments) = &self.segments else {
            return;
        };
        if self.has_primary() {
            let [map, temporal, data] = self.inter.segmentation_update;
            w.flag(map);
            if map {
                w.flag(temporal);
            }
            w.flag(data);
        }
        if !self.sends_segment_data() {
            return;
        }
        const BITS: [u32; 8] = [8, 6, 6, 6, 6, 3, 0, 0];
        for (j, value) in segments.iter().flatten().enumerate() {
            w.flag(value.is_some());
            let bits = BITS[j % 8];
            match value {
                Some(v) if j % 8 < 5 => w.su(i64::from(*v), 1 + bits),
                Some(v) => w.f(*v as u64, bits),
                None => w,
            };
        }
    }

    /// Whether the frame is an inter frame or a switch frame.
    pub(crate) fn is_inter(&self) -> bool {
        self.frame_type == 1 || self.frame_type == 3
    }

    /// `error_resilient_mode`, which a switch frame and a shown key frame have without
    /// saying so.
    fn error_resilient(&self) -> bool {
        self.frame_type == 3
            || (self.frame_type == 0 && self.show_frame)
            || self.error_resilient_mode
    }

    /// The start of the header, up to `refresh_frame_flags` and the order hints after it.
    /// Gives whether the frame uses screen content tools.
    fn start(&self, seq: &Sequence, w: &mut Writer) -> bool {
        if !seq.reduced_still_picture {
            w.f(u64::from(self.frame_type), 2).flag(self.show_frame);
            if !self.show_frame {
                w.flag(self.showable_frame);
            }
            if !(self.frame_type == 3 || (self.frame_type == 0 && self.show_frame)) {
                w.flag(self.error_resilient_mode);
            }
        }
        w.flag(self.disable_cdf_update);
        if seq.frames_choose_screen_content() {
            w.flag(self.allow_screen_content_tools);
        }
        let screen_content = if seq.frames_choose_screen_content() {
            self.allow_screen_content_tools
        } else {
            seq.screen_content == 1
        };
        if screen_content {
            // An intra frame sets force_integer_mv whatever it reads.
            w.flag(!self.is_inter() || self.inter.force_integer_mv);
        }
        if let Some([bits, _]) = seq.id_bits() {
            w.f(u64::from(self.frame_id), bits);
        }
        if !seq.reduced_still_picture && self.frame_type != 3 {
            w.flag(self.size.is_some());
        }
        w.f(u64::from(self.order_hint), seq.order_hint_bits);
        if self.is_inter() && !self.error_resilient() {
            w.f(u64::from(self.inter.primary_ref_frame), 3);
        }
        let all = self.frame_type == 3 || (self.frame_type == 0 && self.show_frame);
        if !all && !seq.reduced_still_picture {
            w.f(u64::from(self.refresh_frame_flags), 8);
        }
        let refresh = if all { 0xFF } else { self.refresh_frame_flags };
        if (self.is_inter() || refresh != 0xFF) && self.error_resilient() {
            for hint in self.ref_order_hints {
                w.f(u64::from(hint), seq.order_hint_bits);
            }
        }
        screen_content
    }

    /// `frame_size( )` and `render_size( )`.
    fn sizes(&self, seq: &Sequence, w: &mut Writer) {
        if let Some([width, height]) = self.size.or((self.frame_type == 3).then_some(seq.size)) {
            let [wb, hb] = seq.size_bits();
            w.f(width as u64 - 1, wb + 1).f(height as u64 - 1, hb + 1);
        }
        if seq.superres {
            w.flag(self.filters.superres.is_some());
            if let Some(coded_denom) = self.filters.superres {
                w.f(u64::from(coded_denom), 3);
            }
        }
        w.flag(self.render_size.is_some());
        if let Some([width, height]) = self.render_size {
            w.f(width as u64 - 1, 16).f(height as u64 - 1, 16);
        }
    }

    /// What an inter frame's header holds between `refresh_frame_flags` and
    /// `disable_frame_end_update_cdf`.
    fn references(&self, seq: &Sequence, screen_content: bool, w: &mut Writer) {
        let inter = &self.inter;
        if seq.order_hint_bits > 0 {
            // frame_refs_short_signaling.
            w.flag(false);
        }
        for idx in inter.ref_frame_idx {
            w.f(u64::from(idx), 3);
            if let Some([bits, delta_bits]) = seq.id_bits() {
                // delta_frame_id_minus_1: how far back the reference frame's ID is.
                let back = self.frame_id.wrapping_sub(self.slot_ids[usize::from(idx)]);
                let delta = back & ((1 << bits) - 1);
                w.f(
                    u64::from(delta.wrapping_sub(1)) & ((1 << delta_bits) - 1),
                    delta_bits,
                );
            }
        }
        if self.size.is_some() && !self.error_resilient() {
            // frame_size_with_refs( ): found_ref 0 for each reference frame, then the sizes.
            w.f(0, 7);
        }
        self.sizes(seq, w);
        if !(screen_content && inter.force_integer_mv) {
            w.flag(inter.allow_high_precision_mv);
        }
        w.flag(inter.interpolation_filter.is_none());
        if let Some(filter) = inter.interpolation_filter {
            w.f(u64::from(filter), 2);
        }
        w.flag(inter.is_motion_mode_switchable);
        if !self.error_resilient() && seq.ref_frame_mvs && seq.order_hint_bits > 0 {
            w.flag(inter.use_ref_frame_mvs);
        }
    }

    /// `global_motion_params( )` of an inter frame.
    fn global_motion(&self, w: &mut Writer) {
        for (kind, params) in self.inter.global_motion {
            w.flag(kind > 0);
            if kind == 0 {
                continue;
            }
            w.flag(kind == 2);
            if kind != 2 {
                w.flag(kind == 1);
            }
            // decode_subexp( ) with `more` times subexp_more_bits set, then subexp_bits.
            let mut param = |index: usize| {
                let (more, bits) = params[index];
                for _ in 0..more {
                    w.flag(true);
                }
                w.flag(false);
                let width = if more == 0 { 3 } else { 2 + more };
                w.f(u64::from(bits) & ((1 << width) - 1), width);
            };
            if kind >= 2 {
                param(2);
                param(3);
                if kind == 3 {
                    param(4);
                    param(5);
                }
            }
            param(0);
            param(1);
        }
    }

    /// The payload of the frame header: `uncompressed_header( )`, without the byte alignment
    /// after it. Gives how many tiles the frame has. `skip_mode_allowed` is `skipModeAllowed`,
    /// which follows from the order hints of the frame's reference frames.
    pub(crate) fn write(&self, seq: &Sequence, skip_mode_allowed: bool, w: &mut Writer) -> usize {
        if !seq.reduced_still_picture {
            w.flag(self.show_existing.is_some());
            if let Some(index) = self.show_existing {
                w.f(u64::from(index), 3);
                return 0;
            }
        }
        let screen_content = self.start(seq, w);
        if self.is_inter() {
            self.references(seq, screen_content, w);
        } else {
            self.sizes(seq, w);
            if screen_content && self.filters.superres.is_none() {
                w.flag(self.allow_intrabc);
            }
        }
        if !seq.reduced_still_picture && !self.disable_cdf_update {
            w.flag(self.disable_frame_end_update_cdf);
        }
        let tiles = self.tile_info(seq, w);
        self.quantization(seq, w);
        self.segmentation(w);
        if self.base_q_idx > 0 {
            w.flag(self.delta_q_res.is_some());
        }
        if let Some(res) = self.delta_q_res.filter(|_| self.base_q_idx > 0) {
            w.f(u64::from(res), 2);
            if !self.allow_intrabc {
                w.flag(self.delta_lf.is_some());
                if let Some((res, multi)) = self.delta_lf {
                    w.f(u64::from(res), 2).flag(multi);
                }
            }
        }
        self.filters(seq, w);
        if self.is_inter() {
            w.flag(self.inter.reference_select);
            if skip_mode_allowed && self.inter.reference_select {
                w.flag(self.inter.skip_mode_present);
            }
            if !self.error_resilient() && seq.warped_motion {
                w.flag(self.inter.allow_warped_motion);
            }
        }
        w.flag(self.reduced_tx_set);
        if self.is_inter() {
            self.global_motion(w);
        }
        if seq.film_grain && (self.show_frame || self.showable_frame) {
            w.flag(self.filters.grain.is_some());
            if let Some(grain) = &self.filters.grain {
                grain.write(self.frame_type, seq.mono, w);
            }
        }
        tiles
    }

    /// `loop_filter_params( )`, `cdef_params( )`, `lr_params( )` and `read_tx_mode( )`.
    fn filters(&self, seq: &Sequence, w: &mut Writer) {
        let lossless = self.coded_lossless();
        if !lossless && !self.allow_intrabc {
            self.filters.loop_filter(seq.mono, w);
            if seq.cdef {
                self.filters.cdef(seq.mono, w);
            }
        }
        let upscaled = self.size.unwrap_or(seq.size)[0];
        let all_lossless = lossless && self.filters.coded_width(upscaled) == upscaled;
        if seq.restoration && !all_lossless && !self.allow_intrabc {
            self.filters.restoration(seq.mono, seq.sb128, w);
        }
        if !lossless {
            w.flag(self.tx_mode_select);
        }
    }
}

/// `skipModeAllowed` (5.9.22) for an inter frame of `order_hint` whose reference frames have
/// the order hints `refs`, with `bits` as `OrderHintBits`.
pub(crate) fn skip_mode_allowed(order_hint: u32, refs: [u8; 7], bits: u32) -> bool {
    if bits == 0 {
        return false;
    }
    let dist = |a: i32, b: i32| {
        let m = 1 << (bits - 1);
        let diff = a - b;
        (diff & (m - 1)) - (diff & m)
    };
    let own = order_hint as i32;
    let (mut forward, mut backward) = (None::<i32>, None::<i32>);
    for hint in refs.map(i32::from) {
        if dist(hint, own) < 0 {
            if forward.is_none_or(|f| dist(hint, f) > 0) {
                forward = Some(hint);
            }
        } else if dist(hint, own) > 0 && backward.is_none_or(|b| dist(hint, b) < 0) {
            backward = Some(hint);
        }
    }
    match (forward, backward) {
        (None, _) => false,
        (Some(_), Some(_)) => true,
        (Some(f), None) => refs.iter().any(|&hint| dist(i32::from(hint), f) < 0),
    }
}
