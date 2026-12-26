//! A slice segment's data (ITU-T H.265, 7.3.8.1): its coding tree units in tile scan, with
//! the context variables started afresh, carried on from the segment before or taken from
//! the row above where tiles, wavefronts and dependent segments say so (9.3.1 and 9.3.2).

use std::sync::Arc;

use pieria_headers::hevc::{Pps, SliceHeader, SliceType, Sps};

use crate::cabac::{Cabac, Contexts, initial};
use crate::error::Corrupt;
use crate::finished::Picture;
use crate::inter::Weights;
use crate::layout::Layout;
use crate::picture::{Current, NO_SLICE, RefEntry};
use crate::rows::Filters;
use crate::scratch::Scratch;
use crate::tools::{Tool, Tools};
use crate::transform::Factors;

mod ctu;
pub(crate) mod cu;
mod pu;
mod qp;
mod tu;

pub(crate) use qp::chroma_qp;

/// What a slice predicts from.
#[derive(Debug, Default)]
pub(crate) struct Refs {
    /// The pictures of its two reference lists.
    pub(crate) lists: [Vec<Arc<Picture>>; 2],
    /// The same pictures' order counts, markings and slots.
    pub(crate) entries: [[RefEntry; 16]; 2],
    /// `ColPic`, where the slice uses temporal vectors.
    pub(crate) col: Option<Arc<Picture>>,
    /// `NoBackwardPredFlag`: no reference picture follows the current one in output order.
    pub(crate) no_backward: bool,
    /// Its explicit prediction weights, if it uses them.
    pub(crate) weights: Option<Weights>,
    /// Whether a picture its lists name isn't there.
    pub(crate) missing: bool,
}

impl Refs {
    /// The entry `ref_idx` of `list`.
    #[inline]
    pub(crate) fn entry(&self, list: usize, ref_idx: usize) -> RefEntry {
        self.entries
            .get(list)
            .and_then(|l| l.get(ref_idx))
            .copied()
            .unwrap_or_default()
    }
}

/// What decoding a slice segment reads besides its data.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Segment<'a> {
    pub(crate) sps: &'a Sps,
    pub(crate) pps: &'a Pps,
    /// The header of the independent segment its slice starts with, which it shares.
    pub(crate) header: &'a SliceHeader,
    /// Whether it is a dependent segment, and `slice_segment_address`.
    pub(crate) dependent: bool,
    pub(crate) address: u32,
    pub(crate) layout: &'a Layout,
    pub(crate) refs: &'a Refs,
    /// The scaling factors, where scaling lists are on.
    pub(crate) factors: Option<&'a Factors>,
    /// The picture's order count.
    pub(crate) poc: i32,
}

/// What one slice segment leaves for the next of its picture.
#[derive(Debug, Clone, Default)]
pub(crate) struct Carried {
    /// The contexts as a segment ended (`TableStateIdxDs`), for a dependent one after it.
    pub(crate) ended: Option<Contexts>,
    /// The contexts after a row's second coding tree unit (`TableStateIdxWpp`).
    pub(crate) wavefront: Option<Contexts>,
    /// `QpY` of the last coding unit decoded (`qPY_PREV`).
    pub(crate) last_qp: i32,
    /// Which of the picture's slices the segments belong to.
    pub(crate) slice_index: u32,
}

/// Sizes and switches a slice's blocks read over and over.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Params {
    pub(crate) bit_depth: u32,
    /// For each of the nine coding tree blocks around the one being decoded, whether its blocks
    /// are available to those of this one.
    pub(crate) near: [[bool; 3]; 3],
    /// `QpBdOffsetY`, which chroma's equals at the bit depths decoded.
    pub(crate) qp_bd_offset: i32,
    pub(crate) ctb_log2: u32,
    pub(crate) min_cb_log2: u32,
    pub(crate) min_tb_log2: u32,
    pub(crate) max_tb_log2: u32,
    /// `Log2MinCuQpDeltaSize`.
    pub(crate) qg_log2: u32,
    /// `Log2ParMrgLevel`.
    pub(crate) merge_level: u32,
    /// `MaxNumMergeCand`.
    pub(crate) max_merge: usize,
    /// `SliceQpY`.
    pub(crate) slice_qp: i32,
    /// The picture's and the slice's chroma QP offsets together, for Cb and Cr.
    pub(crate) chroma_offset: [i32; 2],
    pub(crate) intra_slice: bool,
    pub(crate) b_slice: bool,
}

impl Params {
    fn new(seg: &Segment<'_>) -> Self {
        let (sps, pps, sh) = (seg.sps, seg.pps, seg.header);
        let bit_depth = u32::from(sps.bit_depth_luma_minus8) + 8;
        Self {
            bit_depth,
            near: [[false; 3]; 3],
            qp_bd_offset: 6 * i32::from(sps.bit_depth_luma_minus8),
            ctb_log2: sps.ctb_log2_size(),
            min_cb_log2: sps.min_cb_log2_size(),
            min_tb_log2: sps.min_tb_log2_size(),
            max_tb_log2: sps.max_tb_log2_size(),
            qg_log2: sps
                .ctb_log2_size()
                .saturating_sub(u32::from(pps.diff_cu_qp_delta_depth)),
            merge_level: u32::from(pps.log2_parallel_merge_level_minus2) + 2,
            max_merge: 5usize.saturating_sub(usize::from(sh.five_minus_max_num_merge_cand)),
            slice_qp: 26 + i32::from(pps.init_qp_minus26) + i32::from(sh.slice_qp_delta),
            chroma_offset: [
                i32::from(pps.pps_cb_qp_offset) + i32::from(sh.slice_cb_qp_offset),
                i32::from(pps.pps_cr_qp_offset) + i32::from(sh.slice_cr_qp_offset),
            ],
            intra_slice: sh.slice_type == SliceType::I,
            b_slice: sh.slice_type == SliceType::B,
        }
    }
}

/// A slice segment being decoded.
pub(crate) struct SliceDecoder<'a> {
    pub(crate) sps: &'a Sps,
    pub(crate) pps: &'a Pps,
    pub(crate) sh: &'a SliceHeader,
    pub(crate) lay: &'a Layout,
    pub(crate) refs: &'a Refs,
    pub(crate) factors: Option<&'a Factors>,
    pub(crate) poc: i32,
    pub(crate) p: Params,
    pub(crate) cabac: Cabac<'a>,
    pub(crate) pic: &'a mut Current,
    pub(crate) carried: &'a mut Carried,
    pub(crate) scratch: &'a mut Scratch,
    pub(crate) tools: &'a mut Tools,
    /// The index of the slice among the picture's.
    pub(crate) slice_index: u32,
    /// `QpY` of the coding unit being decoded, and `qPY_PRED` of its quantization group.
    pub(crate) qp_y: i32,
    pub(crate) qp_pred: i32,
    /// `IsCuQpDeltaCoded` and `CuQpDeltaVal`.
    pub(crate) delta_coded: bool,
    pub(crate) cu_qp_delta: i32,
}

/// Decodes the slice segment whose data is `data` into `pic`. A segment that breaks H.265's
/// rules stops where it does; the coding tree unit it stopped in counts as not decoded.
pub(crate) fn decode(
    seg: Segment<'_>,
    data: &[u8],
    pic: &mut Current,
    carried: &mut Carried,
    scratch: &mut Scratch,
    tools: &mut Tools,
) -> Result<(), Corrupt> {
    let p = Params::new(&seg);
    let sh = seg.header;
    let first = seg.address as usize;
    if !seg.dependent {
        carried.last_qp = p.slice_qp;
    }
    let fresh = initial(sh.slice_type, sh.cabac_init, p.slice_qp);
    let mut d = SliceDecoder {
        sps: seg.sps,
        pps: seg.pps,
        sh,
        lay: seg.layout,
        refs: seg.refs,
        factors: seg.factors,
        poc: seg.poc,
        p,
        cabac: Cabac::new(data, fresh),
        slice_index: carried.slice_index,
        qp_y: carried.last_qp,
        qp_pred: carried.last_qp,
        pic,
        carried,
        scratch,
        tools,
        delta_coded: false,
        cu_qp_delta: 0,
    };
    d.cabac.check_start()?;
    d.count_slice(first, seg.dependent);
    let starts_tile = d.lay.starts_tile.get(first) == Some(&true);
    if !starts_tile {
        if d.starts_wavefront_row(first) {
            d.cabac.contexts = d.wavefront_contexts(first, fresh);
        } else if seg.dependent {
            d.cabac.contexts = d.carried.ended.ok_or(Corrupt)?;
        }
    }
    d.run(first, fresh)
}

impl SliceDecoder<'_> {
    fn count_slice(&mut self, first: usize, dependent: bool) {
        self.tools.hit(match self.sh.slice_type {
            SliceType::I => Tool::SliceI,
            SliceType::P => Tool::SliceP,
            SliceType::B => Tool::SliceB,
        });
        if dependent {
            self.tools.hit(Tool::DependentSegment);
        } else if first != 0 {
            self.tools.hit(Tool::LaterSlice);
        }
        self.tools.hit(match self.p.ctb_log2 {
            4 => Tool::Ctb16,
            5 => Tool::Ctb32,
            _ => Tool::Ctb64,
        });
    }

    /// Whether coding tree block `rs` starts a row of its tile with wavefronts on.
    fn starts_wavefront_row(&self, rs: usize) -> bool {
        self.pps.entropy_coding_sync_enabled && self.lay.starts_row.get(rs) == Some(&true)
    }

    /// The contexts a wavefront row starts with at block `rs`: those saved in the row above if
    /// the block above and to the right is available, else fresh ones (9.3.2.1).
    fn wavefront_contexts(&mut self, rs: usize, fresh: Contexts) -> Contexts {
        let wide = self.lay.ctbs_wide;
        if wide == 1 {
            self.tools.hit(Tool::WavefrontNarrow);
        }
        let above_right = rs.checked_sub(wide).map(|a| a + 1);
        let available = above_right.is_some_and(|t| {
            (rs % wide) + 1 < wide
                && self.pic.ctb_slice.get(t) == Some(&self.slice_index)
                && self.lay.tile_of(t) == self.lay.tile_of(rs)
        });
        match self.carried.wavefront.filter(|_| available) {
            Some(saved) => {
                self.tools.hit(Tool::WavefrontSync);
                saved
            }
            None => {
                self.tools.hit(Tool::WavefrontFresh);
                fresh
            }
        }
    }

    /// Decodes coding tree units from raster address `first` to the segment's end.
    fn run(&mut self, first: usize, fresh: Contexts) -> Result<(), Corrupt> {
        let lay = self.lay;
        let mut ts = lay.rs_to_ts.get(first).copied().ok_or(Corrupt)? as usize;
        loop {
            let rs = lay.ts_to_rs.get(ts).copied().ok_or(Corrupt)? as usize;
            let slot = self.pic.ctb_slice.get_mut(rs).ok_or(Corrupt)?;
            if *slot != NO_SLICE {
                return Err(Corrupt); // a block another segment decoded
            }
            *slot = self.slice_index;
            self.p.near = self.near(rs);
            if lay.starts_tile.get(rs) == Some(&true) || self.starts_wavefront_row(rs) {
                self.carried.last_qp = self.p.slice_qp;
            }
            let (x, y) = (rs % lay.ctbs_wide, rs / lay.ctbs_wide);
            self.pic.cover((y + 1) << self.p.ctb_log2);
            let unit = self
                .coding_tree_unit(x << self.p.ctb_log2, y << self.p.ctb_log2, rs)
                .and_then(|()| self.cabac.check());
            if unit.is_err() {
                if let Some(slot) = self.pic.ctb_slice.get_mut(rs) {
                    *slot = NO_SLICE;
                }
                return Err(Corrupt);
            }
            if self.pic.rows.count(y) {
                Filters {
                    lay,
                    sps: self.sps,
                    pps: self.pps,
                    tools: self.tools,
                }
                .run(self.pic);
            }
            let end = self.cabac.terminate();
            let second = rs % lay.ctbs_wide == 1
                || (rs > 1 && lay.tile_of(rs) != lay.tile_of(rs.wrapping_sub(2)));
            if self.pps.entropy_coding_sync_enabled && second {
                self.carried.wavefront = Some(self.cabac.contexts);
            }
            if end {
                self.carried.ended = Some(self.cabac.contexts);
                return Ok(());
            }
            ts += 1;
            let next = lay.ts_to_rs.get(ts).copied().ok_or(Corrupt)? as usize;
            let tile = lay.starts_tile.get(next) == Some(&true);
            if tile || self.starts_wavefront_row(next) {
                // end_of_subset_one_bit, then the next substream from the next whole byte.
                if !self.cabac.terminate() {
                    return Err(Corrupt);
                }
                let at = self.cabac.next_byte();
                self.cabac.start(at);
                self.cabac.check_start()?;
                self.cabac.contexts = if tile {
                    self.tools.hit(Tool::Tiles);
                    fresh
                } else {
                    self.wavefront_contexts(next, fresh)
                };
            }
        }
    }

    /// Whether the block at luma sample (`xn`, `yn`) is available to the one at (`xc`, `yc`),
    /// in the coding tree block being decoded (6.4.1): in the picture, decoded before it, and in
    /// its slice and tile.
    #[inline]
    pub(crate) fn available(&self, xc: usize, yc: usize, xn: i32, yn: i32) -> bool {
        // The picture may end inside any of them.
        if xn >= self.lay.width as i32 || yn >= self.lay.height as i32 {
            return false;
        }
        let log2 = self.p.ctb_log2;
        // Which of the nine coding tree blocks around it is in, itself the fifth.
        let across = (xn >> log2) - (xc >> log2) as i32 + 1;
        let down = (yn >> log2) - (yc >> log2) as i32 + 1;
        if [across, down] == [1; 2] {
            let (xn, yn) = (xn as usize, yn as usize);
            return self.lay.within(xn, yn) <= self.lay.within(xc, yc);
        }
        let row = self.p.near.get(down as usize);
        row.and_then(|r| r.get(across as usize)) == Some(&true)
    }

    /// For each of the nine coding tree blocks around block `rs`, whether its blocks are
    /// available to those of `rs`.
    fn near(&self, rs: usize) -> [[bool; 3]; 3] {
        let (lay, wide) = (self.lay, self.lay.ctbs_wide);
        let (x, y) = (rs % wide, rs / wide);
        let available = |n: usize| {
            self.pic.ctb_slice.get(n) == Some(&self.slice_index)
                && lay.tile_of(n) == lay.tile_of(rs)
                && lay.tile_scan(n) <= lay.tile_scan(rs)
        };
        [0, 1, 2].map(|down| {
            [0, 1, 2].map(|across| {
                let (x, y) = (x + across, y + down);
                (1..=wide).contains(&x) && y > 0 && available((y - 1) * wide + x - 1)
            })
        })
    }
}
