//! The second half of a CELT frame: after the header and the analysis, the energies, the
//! time-frequency changes, the spreading, the boosts and trim, the frame's size, the stereo
//! choices, the allocation and the shapes, in the order the decoder reads them (4.3). The
//! intensity bands by rate and the rate's constants are copied from RFC 6716's reference code;
//! `LICENSE-RFC6716` holds the notice they came with.

use super::analysis::{self, SPREAD_NORMAL};
use super::energy::{self, Coarse};
use super::shapes::{self, Shapes};
use super::{BITRES, Budget, CeltEncoder, Chosen, FRAME, Frame, LM, SPREAD_ICDF, TRIM_ICDF};
use super::{Request, alloc, caps, width};
use crate::celt::BANDS;
use crate::range::encoder::Encoder;

/// The intensity band for a rate in kbit/s per channel pair, above which the channels share
/// one shape (the reference's table).
fn intensity_band(effective_bytes: i32) -> usize {
    let rate = 2 * ((8 * effective_bytes - 80) >> LM) / 5;
    match rate {
        ..35 => 8,
        35..50 => 12,
        50..68 => 16,
        68..84 => 18,
        84..102 => 19,
        102..130 => 20,
        _ => BANDS,
    }
}

impl CeltEncoder {
    /// Codes the frame after its header, into `enc`.
    pub(super) fn code(&mut self, enc: &mut Encoder, f: &Frame, budget: &mut Budget) {
        let c = self.channels;
        // Taken out while the steps below borrow the encoder, and put back at the end.
        let mut bands = std::mem::take(&mut self.x);
        let (x0, x1) = bands.split_at_mut(FRAME);
        let x = [&*x0, &*x1];
        let (mut tf_res, tf_sum) =
            analysis::tf_analysis(x, BANDS, c, f.transient, budget.effective, LM);
        let mut error = [[0f32; BANDS]; 2];
        let coarse = Coarse {
            end: BANDS,
            channels: c,
            lm: LM,
            budget: budget.total_bits,
            available: budget.available,
        };
        energy::coarse(enc, &coarse, &f.log_e, &mut self.old, &mut error);
        analysis::tf_encode(enc, BANDS, f.transient, &mut tf_res, LM, 0);
        let spread = self.spread(enc, f, budget, x);
        let caps = caps(LM, c);
        let (offsets, total_boost) = self.boosts(enc, f, budget, &caps);
        let mut trim = 5;
        if enc.tell_frac() + (6 << BITRES) <= (budget.total_bits << BITRES) - total_boost {
            trim = analysis::trim(x, &f.log_e, BANDS, LM, c);
            enc.icdf(trim as usize, &TRIM_ICDF, 7);
        }
        self.rate(enc, f, budget, (tf_sum, total_boost));
        let (mut intensity, mut dual) = (0, false);
        if c == 2 {
            dual = analysis::dual_stereo(x, LM);
            intensity = intensity_band(budget.effective);
        }
        let mut bits = ((budget.compressed as i32 * 8) << BITRES) - enc.tell_frac() - 1;
        let anti_collapse_rsv = if f.transient && bits >= (LM as i32 + 2) << BITRES {
            1 << BITRES
        } else {
            0
        };
        bits -= anti_collapse_rsv;
        let request = Request {
            start: 0,
            end: BANDS,
            offsets: &offsets,
            caps: &caps,
            trim,
            total: bits,
            channels: c,
            lm: LM,
        };
        let mut chosen = Chosen {
            enc: &mut *enc,
            prev: self.last_coded_bands,
            intensity,
            dual,
        };
        let alloc = alloc::compute(&mut chosen, &request);
        self.last_coded_bands = alloc.coded;
        energy::fine(enc, &mut self.old, &mut error, &alloc.fine, (BANDS, c));
        let shapes = Shapes {
            end: BANDS,
            alloc: &alloc,
            tf_res: &tf_res,
            short_blocks: f.transient,
            spread,
            total_bits: ((budget.compressed as i32 * 8) << BITRES) - anti_collapse_rsv,
            lm: LM,
            amps: &f.amps,
        };
        let y = (c == 2).then_some(&mut *x1);
        shapes::shapes(enc, &shapes, x0, y);
        if anti_collapse_rsv > 0 {
            enc.bits(u32::from(self.consec_transient < 2), 1);
        }
        let left = budget.compressed as i32 * 8 - enc.tell();
        let fine = (&alloc.fine, &alloc.priority);
        energy::finalise(enc, &mut self.old, &error, fine, left, (BANDS, c));
        self.x = bands;
    }

    /// Decides and codes the frame's spreading (4.3.4.3), where the frame has room: from the
    /// bands' shapes, with hysteresis from the frame before's decision, normal for a transient
    /// frame or one of under 10 bytes a channel.
    pub(super) fn spread(
        &mut self,
        enc: &mut Encoder,
        f: &Frame,
        budget: &Budget,
        x: [&[f32]; 2],
    ) -> u32 {
        let c = self.channels;
        let mut spread = SPREAD_NORMAL;
        if enc.tell() + 4 <= budget.total_bits {
            if !f.transient && budget.available >= 10 * c as i32 {
                let update_hf = f.pf_on && !f.transient;
                spread = analysis::spreading(x, &mut self.spreading, update_hf, BANDS, c, LM);
            }
            enc.icdf(spread as usize, &SPREAD_ICDF, 5);
        }
        self.spreading.last = spread;
        spread
    }

    /// Codes each band's boost, as many steps of it as the band wants and the frame has room
    /// for, and gives the boosts and their total, in eighths of a bit (`dynalloc`).
    fn boosts(
        &self,
        enc: &mut Encoder,
        f: &Frame,
        budget: &Budget,
        caps: &[i32; BANDS],
    ) -> ([i32; BANDS], i32) {
        let c = self.channels;
        let wanted = if budget.effective > 50 {
            analysis::boosts(&f.log_e, BANDS, c, LM)
        } else {
            [0; BANDS]
        };
        let total = budget.total_bits << BITRES;
        let mut offsets = [0; BANDS];
        let mut logp = 6;
        let mut total_boost = 0;
        let mut tell = enc.tell_frac();
        for (i, (offset, (&cap, &want))) in
            offsets.iter_mut().zip(caps.iter().zip(&wanted)).enumerate()
        {
            let w = (c as i32 * width(i)) << LM;
            let quanta = (w << BITRES).min((6 << BITRES).max(w));
            let mut loop_logp = logp;
            let mut boost = 0;
            let mut steps = 0;
            while tell + (loop_logp << BITRES) < total - total_boost && boost < cap {
                let flag = steps < want;
                enc.bit_logp(flag, loop_logp as u32);
                tell = enc.tell_frac();
                if !flag {
                    break;
                }
                boost += quanta;
                total_boost += quanta;
                loop_logp = 1;
                steps += 1;
            }
            if steps > 0 {
                logp = (logp - 1).max(2);
            }
            *offset = boost;
        }
        (offsets, total_boost)
    }

    /// The variable bit rate: the frame's size from the target, more for transients and less
    /// for steady frames, steered back towards the target over time, and the frame shrunk to
    /// it.
    fn rate(
        &mut self,
        enc: &mut Encoder,
        f: &Frame,
        budget: &mut Budget,
        (tf_sum, total_boost): (i32, i32),
    ) {
        let c = self.channels as i32;
        let (drift, offset, count) = &mut self.vbr;
        let tell = enc.tell_frac();
        let mut target = budget.vbr_rate + *offset - ((40 * c + 20) << BITRES);
        let bands = BANDS as i32;
        if f.transient || tf_sum < -2 * bands {
            target = 7 * target / 4;
        } else if tf_sum < -bands {
            target = 3 * target / 2;
        } else {
            target -= (target + 14) / 28;
        }
        target += tell;
        let min_allowed = ((tell + total_boost + (1 << (BITRES + 3)) - 1) >> (BITRES + 3)) + 2;
        let mut available = ((target + (1 << (BITRES + 2))) >> (BITRES + 3)).max(min_allowed);
        available = available.min(budget.compressed as i32);
        let mut delta = target - budget.vbr_rate;
        if f.silence {
            available = 2;
            delta = 0;
        }
        let alpha = if *count < 970 {
            *count += 1;
            1.0 / (*count + 20) as f32
        } else {
            0.001
        };
        *drift += (alpha * (delta - *offset - *drift) as f32) as i32;
        *offset = -*drift;
        budget.available = available;
        budget.compressed = budget
            .compressed
            .min(usize::try_from(available).unwrap_or(2));
        enc.shrink(budget.compressed);
    }

    /// Keeps what the next frame needs of this one.
    pub(super) fn finish(&mut self, f: &Frame) {
        if f.silence {
            self.old = [[-28.0; BANDS]; 2];
        }
        self.prefilter = f.prefilter;
        if f.transient {
            self.consec_transient += 1;
        } else {
            self.consec_transient = 0;
        }
    }
}
