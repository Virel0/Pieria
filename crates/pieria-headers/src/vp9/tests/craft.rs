//! Frames made for tests: a frame of a committed stream with its uncompressed header written
//! again from a changed [`FrameHeader`] (6.2's syntax, in order), followed by the frame's own
//! compressed header and tiles. The compressed header still reads where the fields its syntax
//! depends on are kept: `Lossless`, `FrameIsIntra`, `interpolation_filter`, the sign biases and
//! `allow_high_precision_mv`.

use super::super::{CS_RGB, FrameHeader, MAX_SEGMENTS, SEG_LVL_MAX, SWITCHABLE};

/// Bits written from the most significant first.
#[derive(Default)]
struct Bits {
    out: Vec<u8>,
    at: u32,
}

impl Bits {
    fn put(&mut self, value: u32, n: u32) {
        for i in (0..n).rev() {
            if self.at.is_multiple_of(8) {
                self.out.push(0);
            }
            let bit = ((value >> i) & 1) as u8;
            *self.out.last_mut().unwrap() |= bit << (7 - self.at % 8);
            self.at += 1;
        }
    }

    fn flag(&mut self, on: bool) {
        self.put(u32::from(on), 1);
    }

    /// `s(n)`.
    fn signed(&mut self, value: i32, n: u32) {
        self.put(value.unsigned_abs(), n);
        self.flag(value < 0);
    }
}

/// What the header codes besides the values of `FrameHeader`.
#[derive(Default, Clone, Copy)]
pub(super) struct Coding {
    /// The loop filter deltas coded (`update_ref_delta`, `update_mode_delta`); the others are
    /// carried over.
    pub(super) ref_deltas: [bool; 4],
    pub(super) mode_deltas: [bool; 2],
    /// The reference whose size the frame takes (`found_ref`); the size is coded where none.
    pub(super) found_ref: Option<usize>,
}

/// `h`'s uncompressed header followed by `original`'s bytes after its own uncompressed header,
/// whose length `h.uncompressed_size` gives.
pub(super) fn frame(h: &FrameHeader, coding: Coding, original: &[u8]) -> Vec<u8> {
    let mut b = Bits::default();
    b.put(2, 2);
    b.put(u32::from(h.profile & 1), 1);
    b.put(u32::from(h.profile >> 1), 1);
    if h.profile == 3 {
        b.put(0, 1);
    }
    b.put(0, 1); // show_existing_frame
    b.flag(!h.key_frame);
    b.flag(h.show_frame);
    b.flag(h.error_resilient_mode);
    if h.key_frame {
        b.put(0x49_83_42, 24);
        color(&mut b, h);
        size(&mut b, h);
    } else {
        if !h.show_frame {
            b.flag(h.intra_only);
        }
        if !h.error_resilient_mode {
            b.put(u32::from(h.reset_frame_context), 2);
        }
        if h.intra_only {
            b.put(0x49_83_42, 24);
            if h.profile > 0 {
                color(&mut b, h);
            }
            b.put(u32::from(h.refresh_frame_flags), 8);
            size(&mut b, h);
        } else {
            b.put(u32::from(h.refresh_frame_flags), 8);
            for i in 0..3 {
                b.put(u32::from(h.ref_frame_idx[i]), 3);
                b.flag(h.ref_frame_sign_bias[i + 1]);
            }
            match coding.found_ref {
                Some(r) => {
                    for _ in 0..r {
                        b.flag(false);
                    }
                    b.flag(true);
                    b.flag(false); // render_and_frame_size_different
                }
                None => {
                    b.put(0, 3);
                    size(&mut b, h);
                }
            }
            b.flag(h.allow_high_precision_mv);
            b.flag(h.interpolation_filter == SWITCHABLE);
            if h.interpolation_filter != SWITCHABLE {
                let raw = [1, 0, 2, 3][usize::from(h.interpolation_filter)];
                b.put(raw, 2);
            }
        }
    }
    rest(&mut b, h, coding);
    let tail = &original[h.uncompressed_size as usize..];
    b.out.extend_from_slice(tail);
    b.out
}

fn color(b: &mut Bits, h: &FrameHeader) {
    let c = &h.color;
    if h.profile >= 2 {
        b.flag(c.bit_depth == 12);
    }
    b.put(u32::from(c.color_space), 3);
    let odd = h.profile & 1 == 1;
    if c.color_space != CS_RGB {
        b.flag(c.color_range);
        if odd {
            b.flag(c.subsampling[0]);
            b.flag(c.subsampling[1]);
            b.put(0, 1);
        }
    } else if odd {
        b.put(0, 1);
    }
}

/// `frame_size` and `render_size`, the latter the same.
fn size(b: &mut Bits, h: &FrameHeader) {
    b.put(h.size[0] - 1, 16);
    b.put(h.size[1] - 1, 16);
    b.flag(false);
}

/// From `refresh_frame_context` to the trailing bits.
fn rest(b: &mut Bits, h: &FrameHeader, coding: Coding) {
    if !h.error_resilient_mode {
        b.flag(h.refresh_frame_context);
        b.flag(h.frame_parallel_decoding_mode);
    }
    b.put(u32::from(h.coded_frame_context_idx), 2);
    let lf = &h.loop_filter;
    b.put(u32::from(lf.level), 6);
    b.put(u32::from(lf.sharpness), 3);
    b.flag(lf.delta_enabled);
    if lf.delta_enabled {
        let update = coding.ref_deltas.contains(&true) || coding.mode_deltas.contains(&true);
        b.flag(update);
        if update {
            for (on, d) in coding.ref_deltas.iter().zip(lf.ref_deltas) {
                b.flag(*on);
                if *on {
                    b.signed(i32::from(d), 6);
                }
            }
            for (on, d) in coding.mode_deltas.iter().zip(lf.mode_deltas) {
                b.flag(*on);
                if *on {
                    b.signed(i32::from(d), 6);
                }
            }
        }
    }
    let q = &h.quantization;
    b.put(u32::from(q.base_q_idx), 8);
    for d in [q.delta_q_y_dc, q.delta_q_uv_dc, q.delta_q_uv_ac] {
        b.flag(d != 0);
        if d != 0 {
            b.signed(i32::from(d), 4);
        }
    }
    segmentation(b, h);
    tiles(b, h);
    b.put(u32::from(h.compressed_size), 16);
    while !b.at.is_multiple_of(8) {
        b.put(0, 1);
    }
}

fn segmentation(b: &mut Bits, h: &FrameHeader) {
    let s = &h.segmentation;
    b.flag(s.enabled);
    if !s.enabled {
        return;
    }
    let prob = |b: &mut Bits, p: u8| {
        b.flag(p != 255);
        if p != 255 {
            b.put(u32::from(p), 8);
        }
    };
    b.flag(s.update_map);
    if s.update_map {
        for p in s.tree_probs {
            prob(b, p);
        }
        b.flag(s.temporal_update);
        if s.temporal_update {
            for p in s.pred_probs {
                prob(b, p);
            }
        }
    }
    b.flag(s.update_data);
    if s.update_data {
        b.flag(s.abs_or_delta_update);
        for i in 0..MAX_SEGMENTS {
            for j in 0..SEG_LVL_MAX {
                let on = s.feature_enabled[i][j];
                b.flag(on);
                if on {
                    let d = i32::from(s.feature_data[i][j]);
                    b.put(d.unsigned_abs(), [8, 6, 2, 0][j]);
                    if j < 2 {
                        b.flag(d < 0);
                    }
                }
            }
        }
    }
}

fn tiles(b: &mut Bits, h: &FrameHeader) {
    let sb64 = h.mi_size()[0].div_ceil(8);
    let mut min = 0;
    while (64 << min) < sb64 {
        min += 1;
    }
    let mut max = 1;
    while (sb64 >> max) >= 4 {
        max += 1;
    }
    let mut cols = min;
    while cols < max - 1 {
        let more = cols < u32::from(h.tile_cols_log2);
        b.flag(more);
        if !more {
            break;
        }
        cols += 1;
    }
    b.flag(h.tile_rows_log2 > 0);
    if h.tile_rows_log2 > 0 {
        b.flag(h.tile_rows_log2 > 1);
    }
}
