//! Hand-made H.264 streams for cases no encoder at hand makes: a bit writer with Exp-Golomb
//! codes, and the parameter sets and slice headers these tests need, written from ITU-T H.264's
//! syntax (7.3.2.1.1, 7.3.2.2, 7.3.3) for CAVLC frames with order counts as 8-bit LSBs.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    dead_code,
    reason = "a test stops at the first surprise; each test file uses part of this"
)]

/// Bits written most significant first.
#[derive(Default)]
pub struct Writer {
    bits: Vec<bool>,
}

impl Writer {
    pub fn u(&mut self, n: u32, v: u64) -> &mut Self {
        for i in (0..n).rev() {
            self.bits.push(v >> i & 1 == 1);
        }
        self
    }

    pub fn ue(&mut self, v: u32) -> &mut Self {
        let code = u64::from(v) + 1;
        let len = 64 - code.leading_zeros();
        self.u(len - 1, 0).u(len, code)
    }

    pub fn se(&mut self, v: i32) -> &mut Self {
        let k = if v > 0 { 2 * v - 1 } else { -2 * v };
        self.ue(k as u32)
    }

    /// How many bits are written.
    pub fn len(&self) -> usize {
        self.bits.len()
    }

    pub fn align_zeros(&mut self) -> &mut Self {
        while !self.bits.len().is_multiple_of(8) {
            self.bits.push(false);
        }
        self
    }

    pub fn bytes(&mut self, data: &[u8]) -> &mut Self {
        for &b in data {
            self.u(8, u64::from(b));
        }
        self
    }

    /// The NAL unit with header byte `header`: these bits, then the RBSP's trailing bits if
    /// `trailing`, with emulation prevention bytes put in.
    pub fn nal(&self, header: u8, trailing: bool) -> Vec<u8> {
        let mut bits = self.bits.clone();
        if trailing {
            bits.push(true);
        }
        while !bits.len().is_multiple_of(8) {
            bits.push(false);
        }
        let rbsp: Vec<u8> = bits
            .chunks(8)
            .map(|c| c.iter().fold(0u8, |v, &b| v << 1 | u8::from(b)))
            .collect();
        let mut out = vec![header];
        let mut zeros = 0;
        for b in rbsp {
            if zeros >= 2 && b <= 3 {
                out.push(3);
                zeros = 0;
            }
            zeros = if b == 0 { zeros + 1 } else { 0 };
            out.push(b);
        }
        out
    }
}

/// A sequence parameter set: Main profile at `level`, `w` by `h` macroblocks, `refs` reference
/// frames, 16 frame numbers, 8-bit order count LSBs, frames only, and, if `dec_buffering` is
/// given, a VUI with a bitstream restriction giving it as `max_dec_frame_buffering`.
pub fn sps(level: u8, (w, h): (u32, u32), refs: u32, dec_buffering: Option<u32>) -> Vec<u8> {
    let mut s = Writer::default();
    s.u(8, 77).u(8, 0).u(8, level.into()).ue(0); // profile, constraints, level, id
    s.ue(0).ue(0).ue(4); // log2_max_frame_num − 4, order count type 0, its LSBs − 4
    s.ue(refs).u(1, 0).ue(w - 1).ue(h - 1); // refs, gaps, size
    s.u(1, 1).u(1, 1).u(1, 0); // frame_mbs_only, direct_8x8_inference, no cropping
    match dec_buffering {
        None => {
            s.u(1, 0);
        }
        Some(frames) => {
            s.u(1, 1).u(1, 0).u(1, 0).u(1, 0).u(1, 0).u(1, 0); // VUI up to timing
            s.u(1, 0).u(1, 0).u(1, 0).u(1, 1); // no HRD, no pic_struct, a restriction
            s.u(1, 1).ue(0).ue(0).ue(16).ue(16).ue(frames).ue(frames);
        }
    }
    s.nal(0x67, true)
}

/// A picture parameter set: CAVLC, one reference by default in each list, weighted prediction
/// off, QP 26, deblocking control present.
pub fn pps() -> Vec<u8> {
    let mut p = Writer::default();
    p.ue(0).ue(0).u(1, 0).u(1, 0).ue(0); // ids, CAVLC, order in frame, one slice group
    p.ue(0).ue(0).u(1, 0).u(2, 0); // default references, no weights
    p.se(0).se(0).se(0); // QP, QS, chroma offset
    p.u(1, 1).u(1, 0).u(1, 0); // deblocking control, constrained intra, redundant
    p.nal(0x68, true)
}

/// What a slice header says, as far as these tests vary it.
pub struct Slice {
    /// `nal_ref_idc`.
    pub reference: u8,
    pub idr: bool,
    /// `slice_type` 5, 6 or 7 (P, B, I for the whole picture).
    pub slice_type: u32,
    pub frame_num: u64,
    pub order_lsb: u64,
    /// `direct_spatial_mv_pred_flag`, in B slices.
    pub spatial: bool,
    /// Active references of each list, overriding the defaults when given.
    pub active: Option<(u32, u32)>,
    /// Memory management operation 5 in a reference picture's marking.
    pub mmco5: bool,
}

impl Slice {
    /// A writer holding the header; the deblocking filter is off.
    pub fn header(&self) -> Writer {
        let mut w = Writer::default();
        w.ue(0).ue(self.slice_type).ue(0).u(4, self.frame_num);
        if self.idr {
            w.ue(0);
        }
        w.u(8, self.order_lsb);
        let b = self.slice_type == 6;
        if b {
            w.u(1, u64::from(self.spatial));
        }
        if self.slice_type != 7 {
            match self.active {
                Some((l0, l1)) => {
                    w.u(1, 1).ue(l0 - 1);
                    if b {
                        w.ue(l1 - 1);
                    }
                }
                None => {
                    w.u(1, 0);
                }
            }
            w.u(1, 0); // no list 0 modification
            if b {
                w.u(1, 0);
            }
        }
        if self.reference != 0 {
            if self.idr {
                w.u(1, 0).u(1, 0);
            } else if self.mmco5 {
                w.u(1, 1).ue(5).ue(0);
            } else {
                w.u(1, 0);
            }
        }
        w.se(0).ue(1); // slice_qp_delta, deblocking off
        w
    }

    /// The NAL unit's header byte.
    pub fn nal_header(&self) -> u8 {
        (self.reference << 5) | if self.idr { 5 } else { 1 }
    }
}

/// An I_PCM macroblock (mb_type 25 of an I slice) with luma rising by `step` across each row
/// from `base`, chroma 128.
pub fn pcm(w: &mut Writer, base: u8, step: u8) {
    w.ue(25).align_zeros();
    for _ in 0..16 {
        let row: Vec<u8> = (0..16).map(|x| base + step * x).collect();
        w.bytes(&row);
    }
    w.bytes(&[128; 128]);
}
