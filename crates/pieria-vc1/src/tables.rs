//! The standard's code tables (clause 11), as lookup tables built once.

use std::sync::LazyLock;

use crate::vlc::Vlc;

pub(crate) mod cbp;
pub(crate) mod dc;
pub(crate) mod field;
pub(crate) mod field_modes;
mod high_motion_inter;
mod high_motion_intra;
mod high_rate_inter;
mod high_rate_intra;
mod low_motion_inter;
mod low_motion_intra;
mod mid_rate_inter;
mod mid_rate_intra;
pub(crate) mod modes;
pub(crate) mod mv;
pub(crate) mod mv_one;
pub(crate) mod mv_two;
pub(crate) mod scan;
pub(crate) mod small;

/// An AC coding set (clause 8.1.3.4): the code table with what each index means, and the
/// tables the escape modes add from.
#[derive(Debug)]
pub(crate) struct CodingSet {
    /// `ACCOEF1` and `ACCOEF2`.
    pub(crate) vlc: Vlc,
    /// The coefficients of the shortest codes, by the next [`SHORT`] bits.
    pub(crate) short: Box<[Short; 1 << SHORT]>,
    /// Each index's run.
    pub(crate) runs: &'static [u8],
    /// Each index's level.
    pub(crate) levels: &'static [u8],
    /// The first index of a block's last coefficient.
    pub(crate) start_of_last: u32,
    /// The escape index.
    pub(crate) escape: u32,
    /// The delta level by run, for coefficients that aren't last and that are.
    pub(crate) delta_level: [&'static [u8]; 2],
    /// The delta run by level, likewise.
    pub(crate) delta_run: [&'static [u8]; 2],
    /// Each index's codeword and its length, for writing test streams.
    #[cfg(test)]
    pub(crate) raw: Vec<(u32, u8)>,
}

/// How many bits [`CodingSet::short`] looks at.
pub(crate) const SHORT: u32 = 11;

/// A coefficient whose code and sign together are at most [`SHORT`] bits long: the level with its
/// sign in the high 16 bits, whether it is the block's last in bit 15, the run in bits 8 to 14,
/// and the bits of the code and the sign below. 0 where the code is longer, an escape or none.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Short(u32);

impl Short {
    fn new(bits: u32, run: u8, level: i32, last: bool) -> Self {
        let rest = u32::from(last) << 15 | u32::from(run & 0x7F) << 8 | bits;
        Self((level as u32) << 16 | rest)
    }

    /// The bits of the code and the sign, or 0.
    #[inline(always)]
    pub(crate) fn bits(self) -> u32 {
        self.0 & 0xFF
    }

    #[inline(always)]
    pub(crate) fn run(self) -> usize {
        (self.0 >> 8 & 0x7F) as usize
    }

    #[inline(always)]
    pub(crate) fn level(self) -> i32 {
        self.0 as i32 >> 16
    }

    #[inline(always)]
    pub(crate) fn last(self) -> bool {
        self.0 & 0x8000 != 0
    }
}

/// The table of the short codes among `codes` with lengths `lens`, whose runs and levels are
/// `runs` and `levels`, those of last coefficients from index `start_of_last` on.
fn short(
    codes: &[u32],
    lens: &[u8],
    (runs, levels): (&[u8], &[u8]),
    start_of_last: usize,
) -> Box<[Short; 1 << SHORT]> {
    let mut table = Box::new([Short::default(); 1 << SHORT]);
    let coefficients = codes.iter().zip(lens).zip(runs.iter().zip(levels));
    for (index, ((&code, &len), (&run, &level))) in coefficients.enumerate() {
        let bits = u32::from(len) + 1;
        if bits > SHORT {
            continue;
        }
        let level = i32::from(level);
        for (sign, level) in [(0, level), (1, -level)] {
            let first = ((code << 1 | sign) << (SHORT - bits)) as usize;
            let entries = table.iter_mut().skip(first).take(1 << (SHORT - bits));
            entries.for_each(|e| *e = Short::new(bits, run, level, index >= start_of_last));
        }
    }
    table
}

macro_rules! coding_set {
    ($m:ident) => {
        CodingSet {
            vlc: Vlc::new(&$m::CODES, &$m::LENS),
            short: short(
                &$m::CODES,
                &$m::LENS,
                (&$m::RUNS, &$m::LEVELS),
                $m::START_OF_LAST,
            ),
            runs: &$m::RUNS,
            levels: &$m::LEVELS,
            start_of_last: $m::START_OF_LAST as u32,
            escape: $m::RUNS.len() as u32,
            delta_level: [&$m::DELTA_LEVEL, &$m::DELTA_LEVEL_LAST],
            delta_run: [&$m::DELTA_RUN, &$m::DELTA_RUN_LAST],
            #[cfg(test)]
            raw: $m::CODES.into_iter().zip($m::LENS).collect(),
        }
    };
}

/// The macroblock mode and block pattern tables of interlaced frame pictures (clauses 11.1
/// and 11.4).
#[derive(Debug)]
pub(crate) struct Modes {
    /// 4-MV block patterns, by `4MVBPTAB`.
    pub(crate) four_mv_bp: [Vlc; 4],
    /// 2-MV block patterns, by `2MVBPTAB`.
    pub(crate) two_mv_bp: [Vlc; 4],
    /// Macroblock modes where 4-MV is allowed, by `MBMODETAB`.
    pub(crate) frame_mode_four: [Vlc; 4],
    /// Macroblock modes where it isn't.
    pub(crate) frame_mode: [Vlc; 4],
}

/// Every code table, built on first use.
#[derive(Debug)]
pub(crate) struct Tables {
    /// The intra coding sets: high rate, low motion, high motion, mid rate.
    intra: [CodingSet; 4],
    /// The inter coding sets, in the same order.
    inter: [CodingSet; 4],
    /// I picture `CBPCY`.
    pub(crate) cbpcy_i: Vlc,
    /// P and B picture `CBPCY`, by `CBPTAB`.
    pub(crate) cbpcy_p: [Vlc; 4],
    /// Interlaced `CBPCY`, by `ICBPTAB`: the symbol is the pattern less one.
    pub(crate) cbpcy_interlace: [Vlc; 8],
    /// DC differentials: low motion luma and colour, high motion luma and colour.
    pub(crate) dc: [Vlc; 4],
    /// Progressive motion vector differentials, by `MVTAB`.
    pub(crate) mv_diff: [Vlc; 4],
    /// One-reference interlace motion vectors, by `IMVTAB`.
    pub(crate) mv_one_ref: [Vlc; 4],
    /// The macroblock mode and block pattern tables of interlaced frame pictures.
    pub(crate) modes: Modes,
    /// The tables only interlaced field pictures use.
    pub(crate) field: field::FieldTables,
    /// `TTMB` by rate (tables 54 to 56).
    pub(crate) ttmb: [Vlc; 3],
    /// `TTBLK` by rate (tables 62 to 64).
    pub(crate) ttblk: [Vlc; 3],
    /// `SUBBLKPAT` by rate (tables 65 to 67): the symbol is the pattern less one.
    pub(crate) subblkpat: [Vlc; 3],
}

impl Tables {
    /// The coding set of index `index` (`TRANSACFRM` or `TRANSACFRM2`) for a picture of
    /// `pqindex` (tables 71, 72 and 76 to 79).
    pub(crate) fn coding_set(&self, intra: bool, index: u8, pqindex: u8) -> &CodingSet {
        let sets = if intra { &self.intra } else { &self.inter };
        let [high_rate, low_motion, high_motion, mid_rate] = sets;
        match index {
            0 if pqindex <= 8 => high_rate,
            0 => low_motion,
            1 => high_motion,
            _ => mid_rate,
        }
    }
}

/// The tables.
pub(crate) static TABLES: LazyLock<Tables> = LazyLock::new(build);

fn build() -> Tables {
    use cbp::*;
    Tables {
        intra: [
            coding_set!(high_rate_intra),
            coding_set!(low_motion_intra),
            coding_set!(high_motion_intra),
            coding_set!(mid_rate_intra),
        ],
        inter: [
            coding_set!(high_rate_inter),
            coding_set!(low_motion_inter),
            coding_set!(high_motion_inter),
            coding_set!(mid_rate_inter),
        ],
        cbpcy_i: Vlc::new(&CBPCY_I_CODES, &CBPCY_I_LENS),
        cbpcy_p: [
            Vlc::new(&CBPCY_P0_CODES, &CBPCY_P0_LENS),
            Vlc::new(&CBPCY_P1_CODES, &CBPCY_P1_LENS),
            Vlc::new(&CBPCY_P2_CODES, &CBPCY_P2_LENS),
            Vlc::new(&CBPCY_P3_CODES, &CBPCY_P3_LENS),
        ],
        cbpcy_interlace: [
            Vlc::new(&CBPCY_INTERLACE0_CODES, &CBPCY_INTERLACE0_LENS),
            Vlc::new(&CBPCY_INTERLACE1_CODES, &CBPCY_INTERLACE1_LENS),
            Vlc::new(&CBPCY_INTERLACE2_CODES, &CBPCY_INTERLACE2_LENS),
            Vlc::new(&CBPCY_INTERLACE3_CODES, &CBPCY_INTERLACE3_LENS),
            Vlc::new(&CBPCY_INTERLACE4_CODES, &CBPCY_INTERLACE4_LENS),
            Vlc::new(&CBPCY_INTERLACE5_CODES, &CBPCY_INTERLACE5_LENS),
            Vlc::new(&CBPCY_INTERLACE6_CODES, &CBPCY_INTERLACE6_LENS),
            Vlc::new(&CBPCY_INTERLACE7_CODES, &CBPCY_INTERLACE7_LENS),
        ],
        dc: [
            Vlc::new(&dc::DC_LOW_LUMA_CODES, &dc::DC_LOW_LUMA_LENS),
            Vlc::new(&dc::DC_LOW_CHROMA_CODES, &dc::DC_LOW_CHROMA_LENS),
            Vlc::new(&dc::DC_HIGH_LUMA_CODES, &dc::DC_HIGH_LUMA_LENS),
            Vlc::new(&dc::DC_HIGH_CHROMA_CODES, &dc::DC_HIGH_CHROMA_LENS),
        ],
        mv_diff: [
            Vlc::new(&mv::MV_DIFF0_CODES, &mv::MV_DIFF0_LENS),
            Vlc::new(&mv::MV_DIFF1_CODES, &mv::MV_DIFF1_LENS),
            Vlc::new(&mv::MV_DIFF2_CODES, &mv::MV_DIFF2_LENS),
            Vlc::new(&mv::MV_DIFF3_CODES, &mv::MV_DIFF3_LENS),
        ],
        mv_one_ref: [
            Vlc::new(&mv_one::MV_ONE_REF0_CODES, &mv_one::MV_ONE_REF0_LENS),
            Vlc::new(&mv_one::MV_ONE_REF1_CODES, &mv_one::MV_ONE_REF1_LENS),
            Vlc::new(&mv_one::MV_ONE_REF2_CODES, &mv_one::MV_ONE_REF2_LENS),
            Vlc::new(&mv_one::MV_ONE_REF3_CODES, &mv_one::MV_ONE_REF3_LENS),
        ],
        modes: modes(),
        field: field::build(),
        ttmb: small::ttmb(),
        ttblk: small::ttblk(),
        subblkpat: small::subblkpat(),
    }
}

/// The macroblock mode and block pattern tables of interlaced frame pictures.
fn modes() -> Modes {
    use modes::*;
    macro_rules! v {
        ($c:ident, $l:ident) => {
            Vlc::new(&$c, &$l)
        };
    }
    Modes {
        four_mv_bp: [
            v!(FOUR_MV_BP0_CODES, FOUR_MV_BP0_LENS),
            v!(FOUR_MV_BP1_CODES, FOUR_MV_BP1_LENS),
            v!(FOUR_MV_BP2_CODES, FOUR_MV_BP2_LENS),
            v!(FOUR_MV_BP3_CODES, FOUR_MV_BP3_LENS),
        ],
        two_mv_bp: [
            v!(TWO_MV_BP0_CODES, TWO_MV_BP0_LENS),
            v!(TWO_MV_BP1_CODES, TWO_MV_BP1_LENS),
            v!(TWO_MV_BP2_CODES, TWO_MV_BP2_LENS),
            v!(TWO_MV_BP3_CODES, TWO_MV_BP3_LENS),
        ],
        frame_mode_four: [
            v!(FRAME_MODE_FOUR0_CODES, FRAME_MODE_FOUR0_LENS),
            v!(FRAME_MODE_FOUR1_CODES, FRAME_MODE_FOUR1_LENS),
            v!(FRAME_MODE_FOUR2_CODES, FRAME_MODE_FOUR2_LENS),
            v!(FRAME_MODE_FOUR3_CODES, FRAME_MODE_FOUR3_LENS),
        ],
        frame_mode: [
            v!(FRAME_MODE0_CODES, FRAME_MODE0_LENS),
            v!(FRAME_MODE1_CODES, FRAME_MODE1_LENS),
            v!(FRAME_MODE2_CODES, FRAME_MODE2_LENS),
            v!(FRAME_MODE3_CODES, FRAME_MODE3_LENS),
        ],
    }
}

#[cfg(test)]
mod tests;
