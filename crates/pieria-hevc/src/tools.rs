//! Which coding tools a stream reached, counted in debug builds only, so the tests can say
//! what the streams they decode cover. A release build counts nothing.

/// A coding tool, or a case of one worth telling apart.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    /// Coding tree blocks of 16, 32 and 64 samples.
    Ctb16,
    Ctb32,
    Ctb64,
    /// Slices of each type.
    SliceI,
    SliceP,
    SliceB,
    /// A slice after a picture's first, and a dependent slice segment.
    LaterSlice,
    DependentSegment,
    /// More than one tile, and a tile's first block after the picture's first.
    Tiles,
    /// A wavefront row starting from the saved contexts, or afresh.
    WavefrontSync,
    WavefrontFresh,
    /// One in a picture a single coding tree block wide, whose rows all start afresh.
    WavefrontNarrow,
    /// Intra prediction: planar, DC, angular, the NxN partition, and each block size.
    IntraPlanar,
    IntraDc,
    IntraAngular,
    IntraNxN,
    Intra4,
    Intra8,
    Intra16,
    Intra32,
    /// The neighbouring samples filtered, and with the strong filter.
    IntraSmoothed,
    IntraStrong,
    /// A neighbour left out and substituted under constrained intra prediction.
    ConstrainedIntra,
    /// PCM samples.
    Pcm,
    /// Skipped, merged and AMVP prediction units.
    Skip,
    Merge,
    Amvp,
    /// Merging candidates: temporal, combined bi-predictive, zero.
    MergeTemporal,
    MergeCombined,
    MergeZero,
    /// Merging under a parallel merge level above the least.
    MergeParallel,
    /// AMVP candidates: a scaled spatial one, the temporal one.
    AmvpScaled,
    AmvpTemporal,
    /// A collocated vector scaled.
    TemporalScaled,
    /// Asymmetric partitions, and the other partitions of two or four.
    Amp,
    Part2NxN,
    PartNx2N,
    PartNxN,
    /// Prediction from one list, from two, and at fractional positions.
    Uni,
    Bi,
    LumaFraction,
    ChromaFraction,
    /// A block reaching outside its reference picture.
    OutsideReference,
    /// Explicit weights for one list and for two.
    WeightedUni,
    WeightedBi,
    /// A long-term reference picture.
    LongTerm,
    /// Transforms of each size, the DST, transform skip and bypass.
    Dct4,
    Dct8,
    Dct16,
    Dct32,
    Dst,
    TransformSkip,
    Bypass,
    /// Scaling lists.
    ScalingList,
    /// A hidden sign.
    SignHidden,
    /// Horizontal and vertical coefficient scans.
    ScanHorizontal,
    ScanVertical,
    /// A coded `cu_qp_delta_abs`, non-zero chroma QP offsets.
    QpDelta,
    ChromaQpOffset,
    /// Deblocking: luma strong, normal, chroma, and with offsets.
    DeblockStrong,
    DeblockNormal,
    DeblockChroma,
    DeblockOffsets,
    /// An edge left out between slices or tiles.
    DeblockBoundaryOff,
    /// Sample adaptive offset: band, edge, and merged from a neighbour.
    SaoBand,
    SaoEdge,
    SaoMerge,
    /// A split transform tree in an inter coding unit.
    InterTransformSplit,
    /// A picture cropped.
    Cropped,
    /// Ten-bit samples.
    TenBit,
}

/// How many [`Tool`]s there are.
const TOOLS: usize = Tool::TenBit as usize + 1;

impl Tool {
    /// Every tool.
    pub const ALL: [Self; TOOLS] = {
        use Tool::*;
        [
            Ctb16,
            Ctb32,
            Ctb64,
            SliceI,
            SliceP,
            SliceB,
            LaterSlice,
            DependentSegment,
            Tiles,
            WavefrontSync,
            WavefrontFresh,
            WavefrontNarrow,
            IntraPlanar,
            IntraDc,
            IntraAngular,
            IntraNxN,
            Intra4,
            Intra8,
            Intra16,
            Intra32,
            IntraSmoothed,
            IntraStrong,
            ConstrainedIntra,
            Pcm,
            Skip,
            Merge,
            Amvp,
            MergeTemporal,
            MergeCombined,
            MergeZero,
            MergeParallel,
            AmvpScaled,
            AmvpTemporal,
            TemporalScaled,
            Amp,
            Part2NxN,
            PartNx2N,
            PartNxN,
            Uni,
            Bi,
            LumaFraction,
            ChromaFraction,
            OutsideReference,
            WeightedUni,
            WeightedBi,
            LongTerm,
            Dct4,
            Dct8,
            Dct16,
            Dct32,
            Dst,
            TransformSkip,
            Bypass,
            ScalingList,
            SignHidden,
            ScanHorizontal,
            ScanVertical,
            QpDelta,
            ChromaQpOffset,
            DeblockStrong,
            DeblockNormal,
            DeblockChroma,
            DeblockOffsets,
            DeblockBoundaryOff,
            SaoBand,
            SaoEdge,
            SaoMerge,
            InterTransformSplit,
            Cropped,
            TenBit,
        ]
    };
}

/// The counts.
#[derive(Debug, Clone, Default)]
pub(crate) struct Tools {
    #[cfg(debug_assertions)]
    counts: Vec<u64>,
}

impl Tools {
    /// Counts one use of `tool`.
    #[inline(always)]
    pub(crate) fn hit(&mut self, tool: Tool) {
        #[cfg(debug_assertions)]
        {
            if self.counts.is_empty() {
                self.counts = vec![0; TOOLS];
            }
            if let Some(c) = self.counts.get_mut(tool as usize) {
                *c += 1;
            }
        }
        #[cfg(not(debug_assertions))]
        let _ = tool;
    }

    /// Adds the uses `other` counted.
    pub(crate) fn add(&mut self, other: &Self) {
        #[cfg(debug_assertions)]
        {
            self.counts.resize(TOOLS, 0);
            for (c, more) in self.counts.iter_mut().zip(&other.counts) {
                *c += more;
            }
        }
        #[cfg(not(debug_assertions))]
        let _ = other;
    }

    /// How often `tool` was used.
    #[cfg(debug_assertions)]
    pub(crate) fn count(&self, tool: Tool) -> u64 {
        self.counts.get(tool as usize).copied().unwrap_or(0)
    }
}
