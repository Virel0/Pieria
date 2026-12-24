//! The tools counted.

macro_rules! tools {
    ($($(#[$meta:meta])* $name:ident,)*) => {
        /// A coding tool, or a case of one worth telling apart.
        #[doc(hidden)]
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Tool {
            $($(#[$meta])* $name,)*
        }

        impl Tool {
            /// Every tool.
            pub const ALL: &'static [Tool] = &[$(Tool::$name,)*];
        }
    };
}

tools! {
    /// Superblocks of 64 and of 128 samples.
    Sb64,
    Sb128,
    /// Each partition type, and a partition inferred at the frame's edge.
    PartitionNone,
    PartitionHorz,
    PartitionVert,
    PartitionSplit,
    PartitionHorzA,
    PartitionHorzB,
    PartitionVertA,
    PartitionVertB,
    PartitionHorz4,
    PartitionVert4,
    PartitionAtEdge,
    /// Blocks of 4 samples one way, and of 128.
    Block4,
    Block128,
    /// A block without chroma of its own.
    NoChroma,
    /// Intra prediction: each kind of mode.
    IntraDc,
    IntraDirectional,
    IntraSmooth,
    IntraPaeth,
    /// A direction with an angle delta, the edge filtered, the edge upsampled.
    AngleDelta,
    EdgeFilter,
    EdgeUpsample,
    /// The three directional cases: above only, above and left, left only.
    DirectionalAbove,
    DirectionalBoth,
    DirectionalLeft,
    /// Filter intra, chroma from luma, palettes for luma and for chroma.
    FilterIntra,
    Cfl,
    PaletteY,
    PaletteUv,
    /// A palette colour taken from the cache.
    PaletteCache,
    /// A block that skips its residual.
    Skip,
    /// A transform size chosen below the largest.
    TxDepth,
    /// Transforms: each size class, rectangular 2:1 and 4:1 ones.
    Tx4,
    Tx8,
    Tx16,
    Tx32,
    Tx64,
    TxRect2,
    TxRect4,
    /// Transform types: DCT only, with an ADST, identity, one-dimensional.
    TxDct,
    TxAdst,
    TxIdentity,
    Tx1d,
    /// The Walsh-Hadamard transform of lossless blocks.
    Lossless,
    /// A coefficient coded with a Golomb suffix.
    Golomb,
    /// Quantizer matrices.
    QMatrix,
    /// Segmentation: a segment read, and one predicted.
    Segment,
    /// A quantizer index delta, a loop filter delta.
    DeltaQ,
    DeltaLf,
    /// Intra block copy.
    IntraBc,
    /// Inter blocks: a new vector, a candidate past the stack's first for its mode, skip mode.
    NewMv,
    Drl,
    SkipMode,
    /// Candidate vectors from the motion field, and from the extra search.
    MvTemporal,
    MvExtraSearch,
    /// Two reference frames: one before and one after, or both on one side.
    CompoundBidir,
    CompoundUnidir,
    /// How two predictions are joined: by distance, a wedge, their difference, with an intra
    /// prediction.
    CompoundDistance,
    Wedge,
    DiffWeighted,
    InterIntra,
    /// Overlapped motion compensation, a local warp chosen and one used, global motion's warp.
    Obmc,
    LocalWarp,
    LocalWarpUsed,
    GlobalWarp,
    /// A chroma block predicted in parts from its neighbours' vectors.
    ChromaFromNeighbours,
    /// A transform size tree split, a flipped ADST.
    TxSplit,
    TxFlip,
    /// A segment predicted from the frame before.
    SegmentPredicted,
    /// More than one tile.
    Tiles,
    /// Ten-bit samples, monochrome.
    TenBit,
    Monochrome,
    /// The deblocking filter: its narrow filter, and its wide ones over 8 and 16 samples.
    DeblockNarrow,
    DeblockWide8,
    DeblockWide16,
    /// CDEF filtering a block.
    Cdef,
    /// Superres.
    Superres,
    /// Loop restoration: the Wiener filter, the self guided filter, and a frame whose units
    /// choose between them.
    Wiener,
    SelfGuided,
    LrSwitchable,
    /// Film grain added, with its blocks overlapped, with chroma scaled from luma, and with
    /// parameters taken from a reference frame.
    FilmGrain,
    FilmGrainOverlap,
    FilmGrainChromaFromLuma,
    FilmGrainFromReference,
}

/// How many [`Tool`]s there are.
pub(crate) const TOOLS: usize = Tool::ALL.len();
