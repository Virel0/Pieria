//! What a macroblock was decided to be: what the analysis hands to the deblocking filter and
//! the entropy coder.

/// How an inter macroblock is split into partitions, each with vectors of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Split {
    /// One of 16x16.
    Whole,
    /// Two of 16x8, one above the other.
    Rows,
    /// Two of 8x16, side by side.
    Columns,
    /// Four of 8x8.
    Quarters,
}

impl Split {
    /// The first 8x8 block of each partition, in the order coded.
    pub(crate) fn partitions(self) -> &'static [usize] {
        match self {
            Self::Whole => &[0],
            Self::Rows => &[0, 2],
            Self::Columns => &[0, 1],
            Self::Quarters => &[0, 1, 2, 3],
        }
    }

    /// The 8x8 blocks of a partition, counted from its first.
    pub(crate) fn covered(self) -> &'static [usize] {
        match self {
            Self::Whole => &[0, 1, 2, 3],
            Self::Rows => &[0, 1],
            Self::Columns => &[0, 2],
            Self::Quarters => &[0],
        }
    }
}

/// The kinds of macroblock the encoder writes (tables 7-11, 7-13 and 7-14).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Kind {
    /// I_NxN with 4x4 or, with [`Mb::transform_8x8`], 8x8 prediction.
    INxN,
    I16x16,
    IPcm,
    /// P_Skip or B_Skip.
    #[default]
    Skip,
    /// B_Direct_16x16.
    Direct,
    /// A P or B type whose partitions [`Mb::lists`] says the lists of: P_8x8 with every part
    /// whole, and B_8x8 with every part whole or direct.
    Inter(Split),
}

impl Kind {
    pub(crate) fn intra(self) -> bool {
        matches!(self, Self::INxN | Self::I16x16 | Self::IPcm)
    }
}

/// The reference pictures a block predicts from, as bits: list 0's, which come before a B
/// picture, and list 1's, which come after it. With both the predictions' mean is taken.
pub(crate) type Lists = u8;
pub(crate) const PAST: Lists = 1;
pub(crate) const AHEAD: Lists = 2;
pub(crate) const BOTH: Lists = 3;

/// A motion vector in quarter samples: across, down.
pub(crate) type Vector = [i16; 2];

/// Bits of [`Mb::nonzero`] past the sixteen luma blocks': Cb's four and Cr's four blocks of
/// other than DC terms, then the DC blocks of luma, Cb and Cr.
pub(crate) const CHROMA_BITS: u32 = 16;
pub(crate) const LUMA_DC_BIT: u32 = 24;
pub(crate) const CHROMA_DC_BITS: u32 = 25;

/// A macroblock's syntax elements but its levels, which go in a list of their own, a row's
/// macroblocks one after another: for each block marked in [`Mb::nonzero`], in the order
/// coded, all its levels in scan order (16 for a block of other than DC terms too, the first
/// one 0; 64 for an 8x8 block, whose four bits are set together), or for I_PCM the samples.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Mb {
    pub(crate) kind: Kind,
    /// `Intra16x16PredMode`.
    pub(crate) mode_16x16: u8,
    /// `intra_chroma_pred_mode`.
    pub(crate) chroma_mode: u8,
    /// `transform_size_8x8_flag`.
    pub(crate) transform_8x8: bool,
    /// The luma quantiser of its blocks. A macroblock that codes none takes the one before it
    /// instead, which [`crate::picture`] puts here before deblocking.
    pub(crate) qp: u8,
    /// `CodedBlockPatternLuma`, and `CodedBlockPatternChroma` times 16.
    pub(crate) cbp: u8,
    /// How I_NxN codes each 4x4 block's mode, or each 8x8's in the first four, in coding order:
    /// `rem_intra_pred_mode`, or 8 for the predicted mode.
    pub(crate) rem: [u8; 16],
    /// The lists each 8x8 block predicts from, none of them for intra ones.
    pub(crate) lists: [Lists; 4],
    /// Which 8x8 blocks of a B_8x8 macroblock are direct, as bits.
    pub(crate) direct: u8,
    /// By list, each 8x8 block's vector, zero where it doesn't use the list, and by the first
    /// block of each partition its difference from its prediction.
    pub(crate) mv: [[Vector; 4]; 2],
    pub(crate) mvd: [[Vector; 4]; 2],
    /// Which blocks have levels: luma's 4x4 blocks by raster place, then as
    /// [`CHROMA_BITS`] and on say.
    pub(crate) nonzero: u32,
}

impl Mb {
    /// Whether it codes `mb_qp_delta` (7.3.5).
    pub(crate) fn codes_qp(&self) -> bool {
        self.kind == Kind::I16x16 || (self.kind != Kind::IPcm && self.cbp != 0)
    }

    /// Which 8x8 blocks stand still for the direct prediction of a B picture before this one
    /// (`colZeroFlag`, 8.4.1.2.2), as bits: their vector, the first list's if they use it, is
    /// at most a quarter of a sample each way.
    pub(crate) fn still(&self) -> u8 {
        let [past, ahead] = &self.mv;
        let blocks = self.lists.iter().zip(past.iter().zip(ahead));
        blocks
            .enumerate()
            .fold(0, |bits, (b, (&lists, (past, ahead)))| {
                let [x, y] = if lists & PAST != 0 { past } else { ahead };
                let still = lists != 0 && x.unsigned_abs() <= 1 && y.unsigned_abs() <= 1;
                bits | u8::from(still) << b
            })
    }
}
