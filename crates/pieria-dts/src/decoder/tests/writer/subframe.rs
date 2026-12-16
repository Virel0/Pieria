//! One subframe of a crafted frame: side information, LFE samples and subband samples.

use super::{Random, Spec, Writer, index, reach};
use crate::huffman::printed;

/// What the side information chose for one channel.
struct Channel {
    abits: [u8; 32],
    tmode: [u8; 32],
}

impl Spec {
    /// Writes one subframe of `ssc` subsubframes; gives each channel's transient modes.
    pub(super) fn subframe(&self, w: &mut Writer, rng: &mut Random, ssc: usize) -> Vec<[u8; 32]> {
        if !self.extended {
            w.put(ssc as u32 - 1, 2);
            w.put(0, 3);
        }
        self.prediction(w, rng);
        let mut chosen: Vec<Channel> = (0..self.channels)
            .map(|ch| self.allocation(w, rng, ch))
            .collect();
        if ssc > 1 {
            for (ch, c) in chosen.iter_mut().enumerate() {
                let book = printed::tmode(self.thuff[ch]);
                for n in 0..32 {
                    if c.abits[n] > 0 {
                        c.tmode[n] = rng.below(ssc.min(4) as u32) as u8;
                        w.code(book[usize::from(c.tmode[n])]);
                    }
                }
            }
        }
        for (ch, c) in chosen.iter().enumerate() {
            let mut sum = 0;
            for n in 0..32 {
                if c.abits[n] > 0 {
                    for _ in 0..1 + usize::from(c.tmode[n] > 0) {
                        sum = self.scale(w, rng, self.shuff[ch], sum);
                    }
                }
            }
            for _ in self.vq_start[ch]..self.subbands[ch] {
                sum = self.scale(w, rng, self.shuff[ch], sum);
            }
        }
        self.joint(w, rng);
        if self.dynamic_range {
            w.put(rng.below(256), 8);
        }
        if self.crc {
            w.put(0, 16);
        }
        for ch in 0..self.channels {
            for _ in self.vq_start[ch]..self.subbands[ch] {
                w.put(rng.below(1024), 10); // HFREQ
            }
        }
        if self.lff > 0 {
            for _ in 0..2 * usize::from(self.lff) * ssc {
                w.signed(rng.around(127), 8);
            }
            w.put(40 + rng.below(40), 8);
        }
        for sub in 0..ssc {
            for (ch, c) in chosen.iter().enumerate() {
                for n in 0..32 {
                    self.samples(w, rng, ch, n, c.abits[n]);
                }
            }
            if sub + 1 == ssc || self.sync_each {
                w.put(0xffff, 16);
            }
        }
        chosen.iter().map(|c| c.tmode).collect()
    }

    /// Writes `PMODE` for every active subband, then `PVQ` for those predicted: a third of
    /// those below the vector-quantized ones, with random code book indexes, if the spec
    /// predicts.
    fn prediction(&self, w: &mut Writer, rng: &mut Random) {
        let mut predicted = Vec::new();
        for (&s, &v) in self.subbands.iter().zip(&self.vq_start) {
            for n in 0..s {
                let on = self.predict && n < v && rng.below(3) == 0;
                w.put(u32::from(on), 1);
                if on {
                    predicted.push(rng.below(4096));
                }
            }
        }
        for pvq in predicted {
            w.put(pvq, 12);
        }
    }

    /// Writes channel `ch`'s bit allocation indexes: 0 past its active subbands where the code
    /// allows, else 1 (with zero samples).
    fn allocation(&self, w: &mut Writer, rng: &mut Random, ch: usize) -> Channel {
        let bhuff = self.bhuff[ch];
        let mut c = Channel {
            abits: [0; 32],
            tmode: [0; 32],
        };
        for n in 0..self.vq_start[ch] {
            let top = match bhuff {
                0..=4 => self.top.min(12),
                5 => self.top.min(15),
                _ => self.top.min(26),
            };
            let lowest = u32::from(bhuff < 5);
            let a = if n < self.subbands[ch] {
                (lowest + rng.below(u32::from(top) + 1 - lowest)) as u8
            } else {
                lowest as u8
            };
            match bhuff {
                0..=4 => w.code(printed::abits(bhuff)[usize::from(a) - 1]),
                5 => w.put(u32::from(a), 4),
                _ => w.put(u32::from(a), 5),
            }
            c.abits[n] = a;
        }
        c
    }

    /// Writes one scale factor index by `shuff`, a Huffman-coded difference from `sum` or a
    /// plain index, and gives the new index.
    pub(super) fn scale(&self, w: &mut Writer, rng: &mut Random, shuff: u8, sum: i32) -> i32 {
        let (lo, hi) = match shuff {
            6 => self.loud.unwrap_or((48, 72)),
            _ => (24, 36),
        };
        let target = lo + rng.below((hi - lo + 1) as u32) as i32;
        match shuff {
            0..=4 => w.code(printed::scales(shuff)[index(target - sum)]),
            6 => w.put(target as u32, 7),
            _ => w.put(target as u32, 6),
        }
        target
    }

    /// Writes the joint intensity code book selectors and scale factors.
    fn joint(&self, w: &mut Writer, rng: &mut Random) {
        for &j in &self.joinx {
            if j > 0 {
                w.put(0, 3); // JOIN_SHUFF 0, table SA129
            }
        }
        for (ch, &j) in self.joinx.iter().enumerate() {
            if j == 0 {
                continue;
            }
            let source = usize::from(j) - 1;
            for _ in self.subbands[ch]..self.subbands[source] {
                // Around 1, index 64.
                w.code(printed::scales(0)[index(rng.around(12))]);
            }
        }
    }

    /// Writes one subband's eight samples of channel `ch` with quantizer `a`.
    pub(super) fn samples(&self, w: &mut Writer, rng: &mut Random, ch: usize, n: usize, a: u8) {
        if a == 0 {
            return;
        }
        let sel = if a <= 10 {
            self.sel[ch][usize::from(a) - 1]
        } else {
            0
        };
        let reach = reach(a, sel);
        let active = n < self.subbands[ch];
        let mut q = [0i32; 8];
        if active {
            for x in &mut q {
                *x = rng.around(reach);
                if self.sparse > 0 && rng.below(self.sparse) > 0 {
                    *x = 0;
                }
            }
        }
        let huffman =
            a <= 10 && usize::from(sel) < [1, 3, 3, 3, 3, 7, 7, 7, 7, 7][usize::from(a) - 1];
        if huffman {
            let book = printed::audio(a, sel);
            for x in q {
                w.code(book[index(x)]);
            }
        } else if a <= 7 {
            let levels = 2 * reach + 1;
            let bits = [7, 10, 12, 13, 15, 17, 19][usize::from(a) - 1];
            for four in q.chunks(4) {
                let code = four
                    .iter()
                    .rev()
                    .fold(0, |code, &x| code * levels + x + reach);
                w.put(code as u32, bits);
            }
        } else {
            for x in q {
                w.signed(x, usize::from(a) - 3);
            }
        }
    }
}
