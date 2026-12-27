//! A macroblock's coefficients between their reading and their transforms.

/// A macroblock's coefficients in raster order, all zero between macroblocks.
#[derive(Debug, Clone)]
pub(crate) struct Coeffs {
    /// 4x4 luma blocks by `luma4x4BlkIdx`.
    pub(crate) luma: [[i32; 16]; 16],
    /// 8x8 luma blocks by `luma8x8BlkIdx`.
    pub(crate) luma8: [[i32; 64]; 4],
    /// Intra_16x16's DC terms, by the raster position of their blocks.
    pub(crate) dc: [i32; 16],
    pub(crate) dc_coded: bool,
    /// Each chroma component's DC terms, by the raster position of their blocks.
    pub(crate) chroma_dc: [[i32; 4]; 2],
    /// Bit 0 for Cb's DC, bit 1 for Cr's.
    pub(crate) chroma_dc_coded: u8,
    /// Each chroma component's 4x4 blocks.
    pub(crate) chroma: [[[i32; 16]; 4]; 2],
    /// Each component's AC blocks with coefficients, a bit each.
    pub(crate) chroma_coded: [u8; 2],
    /// The luma 4x4 blocks with coefficients, by `luma4x4BlkIdx`; all four of an 8x8 block.
    pub(crate) coded: u16,
}

impl Default for Coeffs {
    fn default() -> Self {
        Self {
            luma: [[0; 16]; 16],
            luma8: [[0; 64]; 4],
            dc: [0; 16],
            dc_coded: false,
            chroma_dc: [[0; 4]; 2],
            chroma_dc_coded: 0,
            chroma: [[[0; 16]; 4]; 2],
            chroma_coded: [0; 2],
            coded: 0,
        }
    }
}

impl Coeffs {
    /// The luma blocks with coefficients as the deblocking filter takes them: bit `4 * y + x`.
    pub(crate) fn nonzero(&self) -> u16 {
        // In each half of the macroblock, blocks 2 and 3 lie a row below 0 and 1, and blocks 4
        // and 5 right of them; the others are where their number says.
        let c = self.coded;
        c & 0xC3C3 | (c & 0x0C0C) << 2 | (c & 0x3030) >> 2
    }

    /// Whether every level and flag is zero, as between macroblocks.
    pub(crate) fn is_clear(&self) -> bool {
        let zero = |b: &[i32]| b.iter().all(|&v| v == 0);
        self.luma.iter().all(|b| zero(b))
            && self.luma8.iter().all(|b| zero(b))
            && zero(&self.dc)
            && self.chroma_dc.iter().all(|b| zero(b))
            && self.chroma.iter().flatten().all(|b| zero(b))
            && !self.dc_coded
            && self.chroma_dc_coded == 0
            && self.chroma_coded == [0; 2]
            && self.coded == 0
    }

    /// Whether a macroblock coded anything: any block, or any DC terms.
    fn any(&self) -> bool {
        self.dc_coded || self.chroma_dc_coded != 0 || self.coded != 0 || self.chroma_coded != [0; 2]
    }

    /// Clears what a macroblock left, whose luma blocks were 8x8 if `t8` and 4x4 if not: the
    /// blocks of the other size were never written.
    pub(super) fn clear(&mut self, t8: bool) {
        // A macroblock with nothing coded wrote nothing.
        if !self.any() {
            debug_assert!(self.is_clear(), "levels with nothing said to be coded");
            return;
        }
        if t8 {
            for (b8, b) in self.luma8.iter_mut().enumerate() {
                if self.coded & (0xF << (4 * b8)) != 0 {
                    b.fill(0);
                }
            }
        } else {
            for blk in ones(self.coded) {
                if let Some(b) = self.luma.get_mut(blk) {
                    b.fill(0);
                }
            }
        }
        self.dc.fill(0);
        self.chroma_dc = [[0; 4]; 2];
        for (comp, blocks) in self.chroma.iter_mut().enumerate() {
            let coded = self.chroma_coded.get(comp).copied().unwrap_or(0);
            for blk in ones(u16::from(coded)) {
                if let Some(b) = blocks.get_mut(blk) {
                    b.fill(0);
                }
            }
        }
        self.dc_coded = false;
        self.chroma_dc_coded = 0;
        self.chroma_coded = [0; 2];
        self.coded = 0;
    }
}

/// The places of the ones of `bits`, from the lowest up.
#[inline(always)]
pub(super) fn ones(mut bits: u16) -> impl Iterator<Item = usize> {
    std::iter::from_fn(move || {
        let place = bits.trailing_zeros() as usize;
        bits &= bits.checked_sub(1)?;
        Some(place)
    })
}
