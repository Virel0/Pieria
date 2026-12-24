//! The headers of crafted streams: a sequence header (5.5) and a frame's uncompressed header
//! (5.9.2), written field by field from what a test asks for.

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
}

impl Sequence {
    /// The bits a frame size takes, less one.
    fn size_bits(&self) -> [u32; 2] {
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
            // No timing info, no display delay, one operating point of every layer, at
            // level 5.1 and the main tier.
            w.f(0, 1).f(0, 1).f(0, 5).f(0, 12).f(13, 5).f(0, 1);
        }
        let [wb, hb] = self.size_bits();
        w.f(u64::from(wb), 4).f(u64::from(hb), 4);
        w.f(self.size[0] as u64 - 1, wb + 1)
            .f(self.size[1] as u64 - 1, hb + 1);
        if !self.reduced_still_picture {
            w.flag(false);
        }
        w.flag(self.sb128)
            .flag(self.filter_intra)
            .flag(self.edge_filter);
        if !self.reduced_still_picture {
            // No inter-intra, masked compound, warped motion or dual filter yet.
            w.f(0, 4);
            w.flag(self.order_hint_bits > 0);
            if self.order_hint_bits > 0 {
                w.f(0, 2);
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
    fn frames_choose_screen_content(&self) -> bool {
        self.reduced_still_picture || self.screen_content == SELECT
    }
}

/// A segment's features: the value of each enabled one (5.9.14).
pub(crate) type Features = [Option<i16>; 8];

/// What a crafted frame header says. The fields keep the specification's names.
#[derive(Debug, Clone, Default)]
pub(crate) struct FrameSpec {
    /// `frame_to_show_map_idx` of a header that only shows a frame decoded before.
    pub(crate) show_existing: Option<u8>,
    /// 0 for a key frame, 2 for an intra-only one.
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
    /// `cdef_bits`, with every strength 0.
    pub(crate) cdef_bits: u8,
    pub(crate) tx_mode_select: bool,
    pub(crate) reduced_tx_set: bool,
}

/// `tile_log2( blkSize, target )`.
fn tile_log2(block: usize, target: usize) -> u32 {
    (0..).find(|&k| (block << k) >= target).unwrap_or(0)
}

impl FrameSpec {
    /// `FrameWidth` and `FrameHeight`.
    pub(crate) fn frame_size(&self, seq: &Sequence) -> [usize; 2] {
        self.size.unwrap_or(seq.size)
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

    /// `quantization_params( )` and `segmentation_params( )`.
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
        w.flag(self.segments.is_some());
        // An intra frame has no primary reference frame: the map and the data are sent.
        const BITS: [u32; 8] = [8, 6, 6, 6, 6, 3, 0, 0];
        for (j, value) in self.segments.iter().flatten().flatten().enumerate() {
            w.flag(value.is_some());
            let bits = BITS[j % 8];
            match value {
                Some(v) if j % 8 < 5 => w.su(i64::from(*v), 1 + bits),
                Some(v) => w.f(*v as u64, bits),
                None => w,
            };
        }
    }

    /// The payload of the frame header: `uncompressed_header( )`, without the byte alignment
    /// after it. Gives how many tiles the frame has.
    pub(crate) fn write(&self, seq: &Sequence, w: &mut Writer) -> usize {
        if !seq.reduced_still_picture {
            w.flag(self.show_existing.is_some());
            if let Some(index) = self.show_existing {
                w.f(u64::from(index), 3);
                return 0;
            }
            w.f(u64::from(self.frame_type), 2).flag(self.show_frame);
            if !self.show_frame {
                w.flag(self.showable_frame);
            }
            if !(self.frame_type == 0 && self.show_frame) {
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
            // force_integer_mv, which an intra frame sets whatever it reads.
            w.flag(true);
        }
        if !seq.reduced_still_picture {
            w.flag(self.size.is_some());
        }
        w.f(u64::from(self.order_hint), seq.order_hint_bits);
        let all = self.frame_type == 0 && self.show_frame;
        if !all && !seq.reduced_still_picture {
            w.f(u64::from(self.refresh_frame_flags), 8);
            if self.refresh_frame_flags != 0xFF && self.error_resilient_mode {
                for hint in self.ref_order_hints {
                    w.f(u64::from(hint), seq.order_hint_bits);
                }
            }
        }
        if let Some([width, height]) = self.size {
            let [wb, hb] = seq.size_bits();
            w.f(width as u64 - 1, wb + 1).f(height as u64 - 1, hb + 1);
        }
        if seq.superres {
            w.flag(false);
        }
        w.flag(self.render_size.is_some());
        if let Some([width, height]) = self.render_size {
            w.f(width as u64 - 1, 16).f(height as u64 - 1, 16);
        }
        if screen_content {
            // allow_intrabc.
            w.flag(false);
        }
        if !seq.reduced_still_picture && !self.disable_cdf_update {
            w.flag(self.disable_frame_end_update_cdf);
        }
        let tiles = self.tile_info(seq, w);
        self.quantization(seq, w);
        if self.base_q_idx > 0 {
            w.flag(self.delta_q_res.is_some());
        }
        if let Some(res) = self.delta_q_res.filter(|_| self.base_q_idx > 0) {
            w.f(u64::from(res), 2).flag(self.delta_lf.is_some());
            if let Some((res, multi)) = self.delta_lf {
                w.f(u64::from(res), 2).flag(multi);
            }
        }
        self.filters(seq, w);
        w.flag(self.reduced_tx_set);
        if seq.film_grain && (self.show_frame || self.showable_frame) {
            // apply_grain.
            w.flag(false);
        }
        tiles
    }

    /// `loop_filter_params( )`, `cdef_params( )`, `lr_params( )` and `read_tx_mode( )`, with
    /// every filter off.
    fn filters(&self, seq: &Sequence, w: &mut Writer) {
        let lossless = self.coded_lossless();
        if !lossless {
            // Levels 0 for luma, sharpness 0, no deltas.
            w.f(0, 6).f(0, 6).f(0, 3).flag(false);
            if seq.cdef {
                w.f(0, 2).f(u64::from(self.cdef_bits), 2);
                for _ in 0..1 << self.cdef_bits {
                    w.f(0, if seq.mono { 6 } else { 12 });
                }
            }
        }
        if seq.restoration && !lossless {
            w.f(0, if seq.mono { 2 } else { 6 });
        }
        if !lossless {
            w.flag(self.tx_mode_select);
        }
    }
}
