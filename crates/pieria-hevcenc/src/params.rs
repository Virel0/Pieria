//! What a stream is like, and its parameter sets and slice segment headers (ITU-T H.265, 7.3.2
//! and 7.3.6, annexes A and E).

mod quantisers;
mod weights;

use pieria_core::{Error, Limits};
use pieria_videnc::bits::{BitWriter, escaped, unit};

use crate::described::Described;
pub(crate) use quantisers::HASTE;
pub(crate) use weights::Weights;

/// The smallest coding block's size, which the coded picture's sides are multiples of.
pub(crate) const MIN_LOG2: u32 = 3;

/// `MaxNumMergeCand`.
const MERGE_MOST: u8 = 3;
/// The same where the time is taken for all of them.
const MERGE_ALL: u8 = 5;

/// How many merge candidates a unit has, in a stream coded thoroughly or not.
pub(crate) fn merge_most(thorough: bool) -> u8 {
    if thorough { MERGE_ALL } else { MERGE_MOST }
}

/// The list whose picture's motion predicts a B picture's (`collocated_from_l0_flag`).
pub(crate) const PAST_LIST: usize = 1;

/// The bits of `slice_pic_order_cnt_lsb`.
const ORDER_BITS: u32 = 8;

/// A slice's kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// Intra coded.
    I,
    /// Predicted from one picture a block.
    P,
    /// From up to two.
    B,
}

/// What every picture of a stream shares.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Shape {
    /// The pictures' width and height as shown.
    pub(crate) size: [usize; 2],
    /// As coded: multiples of the smallest coding block.
    pub(crate) coded: [usize; 2],
    /// The samples' bits, 8 or 10.
    pub(crate) depth: u32,
    /// The coding tree blocks' size, 4 to 6.
    pub(crate) ctu_log2: u32,
    /// Frames a second, as a numerator and a denominator.
    pub(crate) rate: [u32; 2],
    /// The most B pictures in a row.
    pub(crate) between: usize,
    /// The pixels' shape.
    pub(crate) aspect: Option<[u16; 2]>,
    /// What the stream says of the samples.
    pub(crate) described: Described,
    /// Whether blocks of 16 have quantisers of their own, as streams held to a rate or a quality
    /// do.
    pub(crate) deltas: bool,
    /// Whether levels are chosen by their cost with a sign hidden among them, fades are
    /// predicted by weights and ways that can hardly win are left untried, as in all streams but
    /// those of a constant quantiser.
    pub(crate) careful: bool,
    /// Whether the time is taken for what gains less for it, as at a constant quality: more merge
    /// candidates, a vector for each unit of 8 and quarters tried more often.
    pub(crate) thorough: bool,
    /// Whether the stream is made as fast as it is played ([`crate::Speed::Live`]): `careful`, but
    /// only the best way to predict a block is coded in full.
    pub(crate) live: bool,
    /// How much more a live stream leaves untried for its size and rate, 0 to [`HASTE`].
    pub(crate) haste: u64,
    /// Whether the rate held to has so many bits a sample that they take most of the time there is.
    pub(crate) dense: bool,
    /// The finest quantiser of a block, with [`Shape::offset`].
    pub(crate) finest: u8,
    /// `general_level_idc`.
    level: u8,
}

/// A level's `general_level_idc` and its limits (tables A.8 and A.9): `MaxLumaPs`, `MaxLumaSr`, and
/// the main tier's `MaxBR` and `MaxCPB` in thousands of bits, as they are for both profiles.
type Level = (u8, [u64; 4]);

const LEVELS: [Level; 13] = [
    (30, [36_864, 552_960, 128, 350]),
    (60, [122_880, 3_686_400, 1_500, 1_500]),
    (63, [245_760, 7_372_800, 3_000, 3_000]),
    (90, [552_960, 16_588_800, 6_000, 6_000]),
    (93, [983_040, 33_177_600, 10_000, 10_000]),
    (120, [2_228_224, 66_846_720, 12_000, 12_000]),
    (123, [2_228_224, 133_693_440, 20_000, 20_000]),
    (150, [8_912_896, 267_386_880, 25_000, 25_000]),
    (153, [8_912_896, 534_773_760, 40_000, 40_000]),
    (156, [8_912_896, 1_069_547_520, 60_000, 60_000]),
    (180, [35_651_584, 1_069_547_520, 60_000, 60_000]),
    (183, [35_651_584, 2_139_095_040, 120_000, 120_000]),
    (186, [35_651_584, 4_278_190_080, 240_000, 240_000]),
];

impl Shape {
    /// The shape of pictures of `size` and `depth` bits at `rate` frames a second with up to
    /// `between` B pictures in a row, in coding tree blocks of `1 << ctu_log2`, if a level
    /// holds them and `limits` allow a picture.
    pub(crate) fn new(
        size: [u32; 2],
        depth: u8,
        rate: [u32; 2],
        between: usize,
        limits: &Limits,
    ) -> Result<Self, Error> {
        let wrong = |what| Error::Invalid { at: 0, what };
        let [width, height] = size;
        if width < 16 || height < 16 || width % 2 != 0 || height % 2 != 0 {
            return Err(wrong(
                "a picture under 16 samples a side, or of an odd size",
            ));
        }
        if depth != 8 && depth != 10 {
            return Err(Error::Unsupported {
                at: 0,
                what: "samples of other than 8 or 10 bits",
            });
        }
        if rate[0] == 0 || rate[1] == 0 || between > 3 {
            return Err(wrong(
                "a frame rate of zero, or more than three B pictures in a row",
            ));
        }
        let too_much = Error::Unsupported {
            at: 0,
            what: "pictures larger or faster than level 6.2 holds",
        };
        // Before anything is multiplied: no side is longer than the root of 8 times the most
        // samples a level holds (A.4.1).
        if width.max(height) > 16_888 {
            return Err(too_much);
        }
        let coded = size.map(|s| s.div_ceil(8) * 8);
        let samples = u64::from(coded[0]) * u64::from(coded[1]);
        // Samples a second, rounded up.
        let a_second = (samples * u64::from(rate[0])).div_ceil(u64::from(rate[1]));
        let side = u64::from(coded[0].max(coded[1]));
        let holds = |&&(_, [most, most_a_second, ..]): &&Level| {
            samples <= most && a_second <= most_a_second && side * side <= 8 * most
        };
        let Some(&(level, _)) = LEVELS.iter().find(holds) else {
            return Err(too_much);
        };
        limits.allocation(samples * 2 * u64::from(depth.div_ceil(8)), 0)?;
        Ok(Self {
            size: size.map(|s| s as usize),
            coded: coded.map(|s| s as usize),
            depth: u32::from(depth),
            ctu_log2: 6,
            rate,
            between,
            aspect: None,
            described: Described::default(),
            deltas: false,
            careful: false,
            thorough: false,
            live: false,
            haste: 0,
            dense: false,
            finest: 6 * (depth - 8),
            level,
        })
    }

    /// Raises the level to one whose decoders take in `most` bits a second and hold `buffer` bits,
    /// if there is one in the main tier.
    pub(crate) fn hold(&mut self, most: u64, buffer: u64) -> Result<(), Error> {
        let holds = |&&(level, [_, _, rate, held]): &&Level| {
            level >= self.level && most <= 1000 * rate && buffer <= 1000 * held
        };
        let Some(&(level, _)) = LEVELS.iter().find(holds) else {
            return Err(Error::Unsupported {
                at: 0,
                what: "more bits a second, or held, than level 6.2 has in the main tier",
            });
        };
        self.level = level;
        Ok(())
    }

    /// How many coding tree blocks a picture has across.
    pub(crate) fn columns(&self) -> usize {
        self.coded[0].div_ceil(1 << self.ctu_log2)
    }

    /// How many lines of them.
    pub(crate) fn rows(&self) -> usize {
        self.coded[1].div_ceil(1 << self.ctu_log2)
    }

    /// How many pictures a decoder holds, the one it decodes among them, and how many may
    /// come before one that is shown before them.
    fn held(&self) -> (u32, u32) {
        match self.between {
            0 => (2, 0),
            1 | 2 => (3, 1),
            _ => (4, 2),
        }
    }

    /// `profile_tier_level( )` (7.3.3) for the Main or Main 10 profile and the main tier.
    fn profile(&self, w: &mut BitWriter) {
        let profile = if self.depth > 8 { 2 } else { 1 };
        w.u(8, profile);
        // Main streams are Main 10 streams too.
        w.u(
            32,
            if profile == 1 {
                0x6000_0000
            } else {
                0x2000_0000
            },
        );
        // Progressive frames, not packed.
        w.u(4, 0b1001);
        w.u(32, 0);
        w.u(12, 0);
        w.u(8, u32::from(self.level));
    }

    /// The video, sequence and picture parameter sets as NAL units of the byte stream format, and
    /// the SEI messages after them.
    pub(crate) fn parameter_sets(&self) -> Vec<u8> {
        let mut out = Vec::new();
        unit(&mut out, &[32 << 1, 1], &self.video());
        unit(&mut out, &[33 << 1, 1], &self.sequence());
        unit(&mut out, &[34 << 1, 1], &self.picture());
        self.described.messages(&mut out);
        out
    }

    fn ordering(&self, w: &mut BitWriter) {
        let (held, reordered) = self.held();
        w.flag(true);
        w.ue(held - 1);
        w.ue(reordered);
        w.ue(0);
    }

    fn video(&self) -> Vec<u8> {
        let mut w = BitWriter::default();
        w.u(4, 0);
        w.u(2, 0b11);
        w.u(6 + 3, 0);
        w.flag(true);
        w.u(16, 0xFFFF);
        self.profile(&mut w);
        self.ordering(&mut w);
        w.u(6, 0);
        w.ue(0);
        // No timing here, and no extension.
        w.u(2, 0);
        w.trailing()
    }

    fn sequence(&self) -> Vec<u8> {
        let mut w = BitWriter::default();
        w.u(4 + 3, 0);
        w.flag(true);
        self.profile(&mut w);
        w.ue(0);
        w.ue(1);
        for side in self.coded {
            w.ue(side as u32);
        }
        let window = self.coded != self.size;
        w.flag(window);
        if window {
            // In chroma samples: nothing off the left and the top.
            w.ue(0);
            w.ue(((self.coded[0] - self.size[0]) / 2) as u32);
            w.ue(0);
            w.ue(((self.coded[1] - self.size[1]) / 2) as u32);
        }
        w.ue(self.depth - 8);
        w.ue(self.depth - 8);
        w.ue(ORDER_BITS - 4);
        self.ordering(&mut w);
        w.ue(MIN_LOG2 - 3);
        w.ue(self.ctu_log2 - MIN_LOG2);
        // Transform blocks of 4 to 32, split no further than sizes force.
        w.ue(0);
        w.ue(self.ctu_log2.min(5) - 2);
        w.ue(0);
        w.ue(0);
        // No scaling lists or asymmetric partitions; sample adaptive offset; no PCM, no
        // reference picture sets here, no long-term pictures; vectors from
        // other pictures' in time.
        w.u(4, 0b0010);
        w.ue(0);
        w.u(2, 0b01);
        // Strong intra smoothing.
        w.flag(true);
        w.flag(true);
        self.usability(&mut w);
        w.flag(false);
        w.trailing()
    }

    /// `vui_parameters( )` (E.2.1): the pixels' shape, what the samples stand for and the frame rate.
    fn usability(&self, w: &mut BitWriter) {
        w.flag(self.aspect.is_some());
        if let Some([across, down]) = self.aspect {
            w.u(8, 255);
            w.u(16, u32::from(across));
            w.u(16, u32::from(down));
        }
        // No overscan.
        w.flag(false);
        self.described.signal(w);
        // No neutral chroma, fields, frame field information or default display window.
        w.u(4, 0);
        w.flag(true);
        w.u(32, self.rate[1]);
        w.u(32, self.rate[0]);
        // The order count isn't tied to the timing; no HRD; no bitstream restriction.
        w.u(3, 0);
    }

    fn picture(&self) -> Vec<u8> {
        let mut w = BitWriter::default();
        w.ue(0);
        w.ue(0);
        // No dependent slice segments, output flags or extra bits; signs hidden or not; no
        // choice of initial contexts.
        w.u(5, 0);
        w.flag(self.careful);
        w.flag(false);
        w.ue(0);
        w.ue(0);
        w.se(0);
        // No constrained intra prediction or transform skip; a quantiser delta for each
        // coding tree block or block of 16, if any.
        w.u(2, 0);
        w.flag(self.deltas);
        if self.deltas {
            w.ue(self.ctu_log2 - self.group_log2());
        }
        w.se(0);
        w.se(0);
        // No slice chroma offsets; P pictures weighted or not, B pictures not; no bypass or
        // tiles.
        w.flag(false);
        w.flag(self.careful);
        w.u(3, 0);
        // Wavefronts.
        w.flag(true);
        // Filters don't cross slices, of which a picture has one; the deblocking filter as
        // it is by default.
        w.u(2, 0);
        // No scaling lists or list modification.
        w.u(2, 0);
        w.ue(0);
        w.u(2, 0);
        w.trailing()
    }
}

/// A picture another one is predicted from or keeps for later ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Kept {
    /// Its order count less the picture's own.
    pub(crate) delta: i32,
    /// Whether the picture itself is predicted from it.
    pub(crate) used: bool,
}

/// What a picture's slice segment header says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Header {
    /// The slice's kind.
    pub(crate) kind: Kind,
    /// Whether it is an IDR picture.
    pub(crate) key: bool,
    /// Whether other pictures are predicted from it.
    pub(crate) reference: bool,
    /// Its order count since the last IDR picture.
    pub(crate) order: i32,
    /// The pictures a decoder keeps, nearest first.
    pub(crate) kept: Vec<Kept>,
    /// `SliceQpY`.
    pub(crate) qp: i8,
    /// [`Shape::thorough`].
    pub(crate) thorough: bool,
    /// What a P picture's table of weights says, in a stream that has them.
    pub(crate) weights: Option<Weights>,
}

impl Header {
    /// The NAL unit of the picture's one slice, whose rows of coding tree blocks are `rows`,
    /// each a substream of its own (7.3.8.1), as the byte stream format has it.
    #[cfg(test)]
    pub(crate) fn slice(&self, rows: &[Vec<u8>], out: &mut Vec<u8>) {
        self.slice_with(rows, self.offset(), out);
    }

    /// The same of a picture with sample adaptive offsets or without.
    pub(crate) fn slice_with(&self, rows: &[Vec<u8>], offsets: bool, out: &mut Vec<u8>) {
        let mut data = Vec::new();
        let mut sizes = Vec::new();
        for row in rows {
            let before = data.len();
            escaped(&mut data, row);
            sizes.push(data.len() - before);
        }
        let mut w = BitWriter::default();
        w.flag(true);
        if self.key {
            w.flag(false);
        }
        w.ue(0);
        w.ue(match self.kind {
            Kind::B => 0,
            Kind::P => 1,
            Kind::I => 2,
        });
        if !self.key {
            w.u(ORDER_BITS, self.order as u32 & ((1 << ORDER_BITS) - 1));
            self.reference_pictures(&mut w);
            // Vectors in time.
            w.flag(true);
        }
        // Of luma and of chroma.
        w.flag(offsets);
        w.flag(offsets);
        if self.kind != Kind::I {
            w.flag(false);
            if self.kind == Kind::B {
                w.flag(false);
                w.flag(PAST_LIST == 0);
            }
            if self.kind == Kind::P && self.weights.is_some() {
                self.weight_table(&mut w);
            }
            w.ue(u32::from(5 - merge_most(self.thorough)));
        }
        w.se(i32::from(self.qp) - 26);
        // Entry points: every row but the first.
        sizes.pop();
        w.ue(sizes.len() as u32);
        if let Some(&most) = sizes.iter().max() {
            let bits = (usize::BITS - (most.max(2) - 1).leading_zeros()).min(32);
            w.ue(bits - 1);
            for &size in &sizes {
                w.u(bits, (size - 1) as u32);
            }
        }
        let header = w.trailing();
        let kind: u8 = match (self.key, self.reference) {
            (true, _) => 20,
            (false, true) => 1,
            (false, false) => 0,
        };
        out.extend_from_slice(&[0, 0, 0, 1, kind << 1, 1]);
        escaped(out, &header);
        out.extend_from_slice(&data);
    }

    /// Whether the picture has sample adaptive offsets: one that no other is predicted from
    /// gained nothing by them.
    pub(crate) fn offset(&self) -> bool {
        self.reference
    }

    /// `st_ref_pic_set( )` (7.3.7) in the header, as the sequence has none.
    fn reference_pictures(&self, w: &mut BitWriter) {
        w.flag(false);
        let before = self.kept.iter().filter(|k| k.delta < 0);
        let after = self.kept.iter().filter(|k| k.delta > 0);
        w.ue(before.clone().count() as u32);
        w.ue(after.clone().count() as u32);
        for side in [before.collect::<Vec<_>>(), after.collect()] {
            let mut last = 0;
            for kept in side {
                w.ue(kept
                    .delta
                    .wrapping_sub(last)
                    .unsigned_abs()
                    .saturating_sub(1));
                w.flag(kept.used);
                last = kept.delta;
            }
        }
    }
}

#[cfg(test)]
mod tests;
