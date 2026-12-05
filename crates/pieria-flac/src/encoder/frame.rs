//! Writing one frame (RFC 9639, 9): the stereo coding chosen, a subframe per channel, the
//! padding to a whole byte and the CRC-16.

use crate::crc::crc16;
use crate::encoder::header::{self, Header};
use crate::encoder::residual;
use crate::encoder::settings::Tools;
use crate::encoder::subframe::{self, Analyzer, Plan};
use crate::encoder::writer::BitWriter;

/// One signal to code: a channel, or a stereo pair's mid or side.
#[derive(Debug, Default)]
struct Slot {
    signal: Vec<i32>,
    residual: Vec<i32>,
    plan: Option<Plan>,
}

/// Writes frames, reusing its buffers from one to the next.
#[derive(Debug, Default)]
pub(crate) struct FrameWriter {
    /// A slot per channel; for stereo, left, right, mid and side.
    slots: Vec<Slot>,
    analyzer: Analyzer,
    writer: BitWriter,
}

/// How a stereo frame's channels are coded, by channel code (RFC 9639, 9.1.3), and the slots
/// of its two subframes.
const STEREO: [(u8, [usize; 2]); 4] = [(1, [0, 1]), (8, [0, 3]), (9, [3, 1]), (10, [2, 3])];

/// The slots of left, right, mid and side.
const SIDE: usize = 3;

impl FrameWriter {
    /// Encodes the frame `header` describes from `samples`, planar, `header.block_size` per
    /// channel, giving its bytes.
    pub(crate) fn encode(&mut self, samples: &[i32], header: &Header, tools: &Tools) -> &[u8] {
        let n = header.block_size as usize;
        let channels = (samples.len() / n.max(1)).clamp(1, 8);
        let depth = u32::from(header.bits_per_sample);
        // 32-bit stereo's side channel would take 33 bits.
        let stereo = channels == 2 && depth < 32;
        self.slots
            .resize_with(if stereo { 4 } else { channels }, Slot::default);
        for slot in &mut self.slots {
            slot.plan = None;
        }
        for (slot, from) in self.slots.iter_mut().zip(samples.chunks_exact(n.max(1))) {
            slot.signal.clear();
            slot.signal.extend_from_slice(from);
        }
        let (code, chosen) = if stereo {
            self.stereo(n, depth, tools)
        } else {
            ((channels - 1) as u8, [usize::MAX; 2])
        };
        let mut head = [0u8; header::MAX_LEN];
        let len = header::write(
            &Header {
                channel_code: code,
                ..*header
            },
            &mut head,
        );
        let w = &mut self.writer;
        w.clear();
        w.bytes_out(head.get(..len).unwrap_or_default());
        let order: &[usize] = if stereo {
            &chosen
        } else {
            &[0, 1, 2, 3, 4, 5, 6, 7]
        };
        for &index in order.iter().take(channels) {
            let Some(slot) = self.slots.get_mut(index) else {
                continue;
            };
            let bits = depth + u32::from(stereo && index == SIDE);
            let plan = match slot.plan {
                Some(plan) => plan,
                None => subframe::plan(
                    &slot.signal,
                    bits,
                    tools,
                    &mut self.analyzer,
                    &mut slot.residual,
                ),
            };
            subframe::write(w, &slot.signal, &plan, &slot.residual);
        }
        w.align();
        let crc = crc16(w.bytes());
        w.bytes_out(&crc.to_be_bytes());
        w.bytes()
    }

    /// Fills the mid and side slots from left and right, and chooses the stereo coding: its
    /// channel code and its two slots. With a full search, every slot is planned.
    fn stereo(&mut self, n: usize, depth: u32, tools: &Tools) -> (u8, [usize; 2]) {
        let [left, right, mid, side] = self.slots.as_mut_slice() else {
            return (1, [0, 1]);
        };
        mid.signal.clear();
        side.signal.clear();
        for (&l, &r) in left.signal.iter().zip(&right.signal) {
            let (l, r) = (i64::from(l), i64::from(r));
            // Below 32 bits, the sum's half and the difference fit 32 bits.
            mid.signal.push(((l + r) >> 1) as i32);
            side.signal.push((l - r) as i32);
        }
        let mut cost = [0u64; 4];
        for (index, (slot, cost)) in self.slots.iter_mut().zip(cost.iter_mut()).enumerate() {
            let bits = depth + u32::from(index == SIDE);
            *cost = if tools.full_stereo {
                let plan = subframe::plan(
                    &slot.signal,
                    bits,
                    tools,
                    &mut self.analyzer,
                    &mut slot.residual,
                );
                slot.plan = Some(plan);
                plan.bits
            } else {
                estimate(&slot.signal, n, bits)
            };
        }
        let total = |[a, b]: [usize; 2]| {
            cost.get(a)
                .copied()
                .unwrap_or(u64::MAX)
                .saturating_add(cost.get(b).copied().unwrap_or(u64::MAX))
        };
        STEREO
            .into_iter()
            .min_by_key(|&(_, pair)| total(pair))
            .unwrap_or((1, [0, 1]))
    }
}

/// About how many bits `x`, `n` samples of `depth` bits, takes with its best fixed predictor:
/// a quick guess for choosing the stereo coding.
fn estimate(x: &[i32], n: usize, depth: u32) -> u64 {
    if n <= 4 {
        return n as u64 * u64::from(depth);
    }
    let sum = residual::fixed_sums(x, 4, depth)
        .into_iter()
        .min()
        .unwrap_or(u64::MAX);
    let count = (n - 4) as u64;
    let k = 63u32.saturating_sub((sum / count).leading_zeros());
    count * u64::from(k + 1) + (sum >> k)
}

#[cfg(test)]
mod tests;
