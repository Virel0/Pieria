//! The macroblock layer of progressive B pictures (clause 8.4.5, table 30).

use pieria_headers::vc1::{MvMode, Profile};

use crate::block::Damaged;
use crate::frame::Frame;
use crate::mc;
use crate::mv::{MvData, chroma_mv, median3};
use crate::pic::Pic;
use crate::predict::Prediction;
use crate::state::Mv;

/// Figure 70's fractions by `BFRACTION`'s row of table 40: numerator and denominator.
const FRACTIONS: [(i32, i32); 21] = [
    (1, 2),
    (1, 3),
    (2, 3),
    (1, 4),
    (3, 4),
    (1, 5),
    (2, 5),
    (3, 5),
    (4, 5),
    (1, 6),
    (5, 6),
    (1, 7),
    (2, 7),
    (3, 7),
    (4, 7),
    (5, 7),
    (6, 7),
    (1, 8),
    (3, 8),
    (5, 8),
    (7, 8),
];
const INVERSE: [i32; 8] = [256, 128, 85, 64, 51, 43, 37, 32];

/// How a B macroblock predicts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    Forward,
    Backward,
    Interpolated,
    Direct,
}

/// `BFRACTION`'s fraction, and the direct mode scale factor it gives (figure 70).
pub(crate) fn fraction(bfraction: u8) -> ((i32, i32), i32) {
    let (n, d) = FRACTIONS
        .get(usize::from(bfraction))
        .copied()
        .unwrap_or((1, 2));
    let inverse = INVERSE.get((d - 1) as usize).copied().unwrap_or(128);
    ((n, d), n * inverse)
}

impl Pic<'_> {
    /// The direct mode vectors of the macroblock at (`mbx`, `mby`), forward and backward
    /// (figure 69), from the vector of the macroblock at its place in the later anchor.
    pub(crate) fn direct_mvs(&self, mbx: usize, mby: usize) -> ((i32, i32), (i32, i32)) {
        let colocated = self
            .colocated
            .get(mby * self.mb_w * 4 + mbx * 2)
            .copied()
            .unwrap_or_default();
        let (x, y) = (i32::from(colocated.x), i32::from(colocated.y));
        let (_, factor) = fraction(self.h.bfraction);
        let scale = |v: i32, f: i32| {
            if self.h.mv_mode == MvMode::OneMv {
                (v * f + 128) >> 8
            } else {
                2 * ((v * f + 255) >> 9)
            }
        };
        let pull = |v: (i32, i32)| {
            let one = |v: i32, at: usize, count: usize| {
                let q = (at * 64) as i32;
                (q + v).clamp(-60, (count * 64) as i32 - 4) - q
            };
            (one(v.0, mbx, self.mb_w), one(v.1, mby, self.mb_h))
        };
        (
            pull((scale(x, factor), scale(y, factor))),
            pull((scale(x, factor - 256), scale(y, factor - 256))),
        )
    }

    /// The predictor of the macroblock's vector from `grid`, the forward or the backward
    /// vectors (clauses 8.4.5.7 and 8.4.5.8).
    fn predict_b(&self, grid: &[Mv], at: (usize, usize)) -> (i32, i32) {
        if self.advanced() {
            return self.predict_mv(grid, at, 0, true).0;
        }
        // The Main profile's pull-back differs: undo the usual one by predicting again.
        let [a, b, c] = self.candidates(grid, at, 0, true);
        let (b, c) = if self.mb_w == 1 { (None, None) } else { (b, c) };
        let v = |m: Option<Mv>| match m {
            Some(m) if !m.intra => (i32::from(m.x), i32::from(m.y)),
            _ => (0, 0),
        };
        let (va, vb, vc) = (v(a), v(b), v(c));
        let (px, py) = match (a, b, c) {
            (Some(_), None, None) => va,
            (Some(_), ..) => (median3(va.0, vb.0, vc.0), median3(va.1, vb.1, vc.1)),
            (None, _, Some(_)) => vc,
            _ => (0, 0),
        };
        let one = |p: i32, at: usize, count: usize| {
            let q = (at * 32) as i32;
            (q + p).clamp(-28, (count * 32) as i32 - 4) - q
        };
        (one(px, at.0, self.mb_w), one(py, at.1, self.mb_h))
    }

    /// Decodes the macroblock at (`mbx`, `mby`) of a progressive B picture.
    pub(crate) fn b_mb(&mut self, mbx: usize, mby: usize) -> Result<(), Damaged> {
        let index = mby * self.mb_w + mbx;
        let at = (mbx, mby);
        let h = self.h;
        let direct = self.plane_bit(h.planes.directmb.as_ref(), index);
        let skipped = self.plane_bit(h.planes.skipmb.as_ref(), index);
        let slice = self.slice_top as u16;
        if let Some(mb) = self.mb_mut(mbx, mby) {
            mb.decoded = true;
            mb.skipped = skipped;
            mb.slice = slice;
        }
        let mut first = MvData::default();
        let mut mode = Mode::Direct;
        if !direct {
            if !skipped {
                first = self.mv_data()?;
            }
            if first.intra {
                let intra = Mv {
                    intra: true,
                    ..Mv::default()
                };
                Self::store_mv(&mut self.st.mv, self.mb_w, at, 0, true, intra);
                Self::store_mv(&mut self.st.mv_back, self.mb_w, at, 0, true, intra);
                return self.p_intra_mb(mbx, mby, first.more);
            }
            // Table 57: the short code names the nearer anchor's direction.
            let ((n, d), _) = fraction(h.bfraction);
            let late = n * 2 >= d;
            mode = if !self.bits.bit() {
                if late { Mode::Backward } else { Mode::Forward }
            } else if !self.bits.bit() {
                if late { Mode::Forward } else { Mode::Backward }
            } else {
                Mode::Interpolated
            };
        }
        let (direct_f, direct_b) = self.direct_mvs(mbx, mby);
        let mut more = first.more;
        let pair = |v: (i32, i32)| Mv {
            x: v.0 as i16,
            y: v.1 as i16,
            ..Mv::default()
        };
        let (forward, backward) = match mode {
            Mode::Direct => {
                more = !skipped;
                (pair(direct_f), pair(direct_b))
            }
            Mode::Forward => {
                let pred = self.predict_b(&self.st.mv, at);
                (self.add_mv(&first, pred), pair(direct_b))
            }
            Mode::Backward => {
                let pred = self.predict_b(&self.st.mv_back, at);
                (pair(direct_f), self.add_mv(&first, pred))
            }
            Mode::Interpolated => {
                // BMV1 is the backward vector, BMV2 the forward one.
                let pred = self.predict_b(&self.st.mv_back, at);
                let backward = self.add_mv(&first, pred);
                let mut second = MvData::default();
                if first.more {
                    second = self.mv_data()?;
                    if second.intra {
                        return Err(Damaged);
                    }
                    more = second.more;
                }
                let pred = self.predict_b(&self.st.mv, at);
                (self.add_mv(&second, pred), backward)
            }
        };
        Self::store_mv(&mut self.st.mv, self.mb_w, at, 0, true, forward);
        Self::store_mv(&mut self.st.mv_back, self.mb_w, at, 0, true, backward);
        let mut prediction = Prediction::default();
        match (mode, self.fwd, self.bwd) {
            (Mode::Forward, Some(f), _) => self.predict_b_from(f, at, forward, &mut prediction),
            (Mode::Backward, _, Some(b)) => self.predict_b_from(b, at, backward, &mut prediction),
            (_, Some(f), Some(b)) => {
                self.predict_b_from(f, at, forward, &mut prediction);
                let mut other = Prediction::default();
                self.predict_b_from(b, at, backward, &mut other);
                mc::average(&mut prediction.y, &other.y);
                for (a, b) in prediction.c.iter_mut().zip(&other.c) {
                    mc::average(a, b);
                }
            }
            _ => {}
        }
        let mut cbp = 0;
        let mut q = self.edge_quant(mbx, mby);
        if more {
            cbp = self.read_cbp()?;
            if self.mquant_coded() {
                q = self.read_mquant()?;
            }
        }
        self.inter_blocks(at, cbp, q, &prediction, more)
    }

    /// Predicts a B macroblock from one anchor with the vector `mv`: its luma, and its colour
    /// difference blocks with the vector derived from the luma's as adjusted (clause 8.4.6.1).
    fn predict_b_from(&self, frame: &Frame, at: (usize, usize), mv: Mv, out: &mut Prediction) {
        let v = (i32::from(mv.x), i32::from(mv.y));
        let place = ((at.0 * 16) as i32, (at.1 * 16) as i32);
        let v = self.pull_back(v, place, 16);
        let r = self.reference(frame, 0);
        let bicubic = self.h.mv_mode == MvMode::OneMv;
        let luma_at = (place.0 * 4 + v.0, place.1 * 4 + v.1);
        mc::luma(&r, luma_at, (16, 16), bicubic, self.rnd, &mut out.y);
        let c = chroma_mv(v.0, v.1, self.c.fast_uv_mc);
        for (plane, out) in out.c.iter_mut().enumerate() {
            let r = self.reference(frame, plane + 1);
            let chroma_at = (place.0 * 2 + c.0, place.1 * 2 + c.1);
            mc::bilinear(&r, chroma_at, (8, 8), self.rnd, out);
        }
    }

    /// Whether the stream is of the Main profile.
    #[inline]
    pub(crate) fn main_profile(&self) -> bool {
        self.c.profile == Profile::Main
    }
}
