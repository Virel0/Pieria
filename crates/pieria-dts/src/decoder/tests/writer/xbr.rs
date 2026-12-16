//! XBR residuals of a crafted frame (ETSI TS 102 114, 6.3), in the substream after its core
//! frame: a header and channel sets whose subframes follow the core's, random quantizers and
//! scale factors, and random samples from the frame's generator.

use super::extension::codes;
use super::{Random, Spec, Writer};

/// What a crafted frame's XBR frame carries.
#[derive(Clone)]
pub(in crate::decoder) struct Xbr {
    /// Each set's channels' coded subbands (`naXBRActiveBands`); the first set's channels are
    /// the core's first.
    pub(in crate::decoder) bands: Vec<Vec<usize>>,
    /// Whether the core's transient modes split the scale factors (`nXBRTMODEFlag`).
    pub(in crate::decoder) transients: bool,
    /// The lowest and highest `ABITSH` a subband may take.
    pub(in crate::decoder) abits: (u8, u8),
    /// A set whose last `DSYNC` word is written wrong, as damage.
    pub(in crate::decoder) damaged: Option<usize>,
}

/// A `SEL` that names no Huffman code book.
const NO_HUFFMAN: u8 = 7;

impl Xbr {
    /// The XBR frame for a core frame of `core`, whose subframes chose `tmodes`, by subframe
    /// and channel, and whose channels have `shuff`, the core's then its sets'.
    pub(in crate::decoder) fn write(
        &self,
        core: &Spec,
        tmodes: &[Vec<[u8; 32]>],
        shuff: &[u8],
        rng: &mut Random,
    ) -> Vec<u8> {
        let mut first = 0;
        let bodies: Vec<Vec<u8>> = self
            .bands
            .iter()
            .enumerate()
            .map(|(index, bands)| {
                let place = Place {
                    first,
                    shuff,
                    damaged: self.damaged == Some(index),
                };
                let body = self.set(core, tmodes, &place, bands, rng);
                first += bands.len();
                body
            })
            .collect();
        let mut h = Writer::default();
        h.put(0x655e_315e, 32);
        h.put(0, 6); // nHeaderSizeXBR, set below
        h.put(bodies.len() as u32 - 1, 2);
        for b in &bodies {
            h.put(b.len() as u32 - 1, 14);
        }
        h.put(u32::from(self.transients), 1);
        for bands in &self.bands {
            h.put(bands.len() as u32 - 1, 3);
            h.put(1, 2); // six bits a channel's subband count
            for &b in bands {
                h.put(b as u32 - 1, 6);
            }
        }
        let mut head = h.bytes;
        let size = head.len() + 2;
        head[4] |= ((size - 1) as u8) << 2;
        let crc = crate::xll::crc16(&head[4..]);
        head.extend(crc.to_be_bytes());
        head.extend(bodies.concat());
        head
    }

    /// One channel set's subframes, its channels from channel `place.first` on.
    fn set(
        &self,
        core: &Spec,
        tmodes: &[Vec<[u8; 32]>],
        place: &Place<'_>,
        bands: &[usize],
        rng: &mut Random,
    ) -> Vec<u8> {
        let first = place.first;
        let mut w = Writer::default();
        let (lo, hi) = self.abits;
        for (s, &ssc) in core.subframes.iter().enumerate() {
            let shuff = |ch: usize| place.shuff.get(first + ch).copied().unwrap_or(0);
            let tmode = |ch: usize, n: usize| {
                let t = tmodes[s].get(first + ch).map_or(0, |t| t[n]);
                if self.transients { t } else { 0 }
            };
            for _ in bands {
                w.put(3, 2); // five bits an index
            }
            let abits: Vec<Vec<u8>> = bands
                .iter()
                .map(|&b| {
                    (0..b)
                        .map(|_| {
                            let a = u32::from(lo) + rng.below(u32::from(hi - lo) + 1);
                            w.put(a, 5);
                            a as u8
                        })
                        .collect()
                })
                .collect();
            for ch in 0..bands.len() {
                w.put(if shuff(ch) == 6 { 7 } else { 6 }, 3);
            }
            // Indexes both tables have, so that the wrong table gives other scale factors.
            for (ch, a) in abits.iter().enumerate() {
                let (low, span) = if shuff(ch) == 6 { (30, 30) } else { (20, 20) };
                for (n, _) in a.iter().enumerate().filter(|(_, a)| **a > 0) {
                    for _ in 0..1 + usize::from(tmode(ch, n) > 0) {
                        w.put(low + rng.below(span), if shuff(ch) == 6 { 7 } else { 6 });
                    }
                }
            }
            for sub in 0..ssc {
                for a in &abits {
                    for &a in a.iter().filter(|&&a| a > 0) {
                        codes(&mut w, rng, a, NO_HUFFMAN);
                    }
                }
                if sub + 1 == ssc || core.sync_each {
                    let last = s + 1 == core.subframes.len() && sub + 1 == ssc;
                    w.put(
                        if last && place.damaged {
                            0xfffe
                        } else {
                            0xffff
                        },
                        16,
                    );
                }
            }
        }
        w.bytes
    }
}

/// Where a set's channels start among the frame's, every channel's `SHUFF`, and whether the
/// set is written damaged.
struct Place<'a> {
    first: usize,
    shuff: &'a [u8],
    damaged: bool,
}
