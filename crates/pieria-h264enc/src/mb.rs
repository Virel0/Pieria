//! What a macroblock was decided to be: what the analysis hands to the deblocking filter and
//! the entropy coder.

/// The kinds of macroblock the encoder writes (tables 7-11 and 7-13).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Kind {
    /// I_NxN with 4x4 or, with [`Mb::transform_8x8`], 8x8 prediction.
    INxN,
    I16x16,
    IPcm,
    #[default]
    PSkip,
    P16x16,
    P16x8,
    P8x16,
    /// P_8x8 with every part whole.
    P8x8,
}

impl Kind {
    pub(crate) fn intra(self) -> bool {
        matches!(self, Self::INxN | Self::I16x16 | Self::IPcm)
    }

    /// The first 8x8 block of each partition, in the order coded.
    pub(crate) fn partitions(self) -> &'static [usize] {
        match self {
            Self::P16x16 => &[0],
            Self::P16x8 => &[0, 2],
            Self::P8x16 => &[0, 1],
            Self::P8x8 => &[0, 1, 2, 3],
            _ => &[],
        }
    }
}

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
    /// The luma quantiser of its blocks. A macroblock that codes no quantiser takes the one
    /// before it instead, which the deblocking filter works out.
    pub(crate) qp: u8,
    /// `CodedBlockPatternLuma`, and `CodedBlockPatternChroma` times 16.
    pub(crate) cbp: u8,
    /// How I_NxN codes each 4x4 block's mode, or each 8x8's in the first four, in coding order:
    /// `rem_intra_pred_mode`, or 8 for the predicted mode.
    pub(crate) rem: [u8; 16],
    /// Each 8x8 block's vector, and by the first block of each partition its difference from
    /// its prediction.
    pub(crate) mv: [Vector; 4],
    pub(crate) mvd: [Vector; 4],
    /// Which blocks have levels: luma's 4x4 blocks by raster place, then as
    /// [`CHROMA_BITS`] and on say.
    pub(crate) nonzero: u32,
}

impl Mb {
    /// Whether it codes `mb_qp_delta` (7.3.5).
    pub(crate) fn codes_qp(&self) -> bool {
        self.kind == Kind::I16x16 || (self.kind != Kind::IPcm && self.cbp != 0)
    }
}
