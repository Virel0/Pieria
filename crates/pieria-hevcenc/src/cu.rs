//! A coding unit as it was decided, and what its neighbours need to know of it.

/// A motion vector in quarter samples: across, then down.
pub(crate) type Mv = [i16; 2];

/// How a block is predicted from other pictures: a vector for each list, used where `refs`
/// isn't negative.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Motion {
    /// The vectors into list 0 and list 1.
    pub(crate) mv: [Mv; 2],
    /// The reference index in each list, or -1.
    pub(crate) refs: [i8; 2],
}

impl Motion {
    /// No prediction from other pictures.
    pub(crate) const NONE: Self = Self {
        mv: [[0; 2]; 2],
        refs: [-1; 2],
    };

    /// Whether list `list` is used.
    pub(crate) fn uses(&self, list: usize) -> bool {
        self.refs.get(list).is_some_and(|&r| r >= 0)
    }
}

/// How a coding unit is predicted, as its syntax says it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pred {
    /// From its own picture: luma's mode of 0 to 34, and `intra_chroma_pred_mode` of 0 to 4.
    Intra {
        /// `IntraPredModeY`.
        luma: u8,
        /// `intra_chroma_pred_mode`.
        chroma: u8,
    },
    /// With a merge candidate's motion and no levels.
    Skip {
        /// `merge_idx`.
        index: u8,
    },
    /// With a merge candidate's motion.
    Merge {
        /// `merge_idx`.
        index: u8,
    },
    /// With vectors of its own.
    Inter {
        /// A bit for each list used.
        lists: u8,
        /// Each list's vector less its predictor.
        mvd: [Mv; 2],
        /// Each list's `mvp_lX_flag`.
        mvp: [u8; 2],
    },
}

/// A coding unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Cu {
    /// Its size.
    pub(crate) log2: u8,
    /// How it is predicted.
    pub(crate) pred: Pred,
    /// Its motion, if it is predicted from other pictures.
    pub(crate) motion: Motion,
    /// For luma, Cb and Cr, a bit for each transform unit with levels.
    pub(crate) cbf: [u8; 3],
    /// Its luma quantiser, with [`crate::params::Shape::offset`].
    pub(crate) qp: u8,
    /// How far that is from the one before, if the unit is the one to say so for its coding
    /// tree block: the first with levels (7.3.8.14).
    pub(crate) delta: Option<i8>,
}

impl Cu {
    /// What stands for no unit.
    pub(crate) const NONE: Self = Self {
        log2: 0,
        pred: Pred::Intra { luma: 1, chroma: 4 },
        motion: Motion::NONE,
        cbf: [0; 3],
        qp: 0,
        delta: None,
    };
}

/// What is known of 8x8 samples of a picture once they are coded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Cell {
    /// The size of the coding unit they are in, or 0 if they aren't coded yet.
    pub(crate) log2: u8,
    /// Whether that one is intra coded, and its luma mode then.
    pub(crate) intra: Option<u8>,
    /// Whether it is skipped.
    pub(crate) skip: bool,
    /// Whether their transform unit has luma levels.
    pub(crate) coded: bool,
    /// Their luma quantiser, as [`Cu::qp`].
    pub(crate) qp: u8,
    /// Their motion.
    pub(crate) motion: Motion,
}

impl Cell {
    /// Samples not coded yet, or outside the picture.
    pub(crate) const NONE: Self = Self {
        log2: 0,
        intra: None,
        skip: false,
        coded: false,
        qp: 0,
        motion: Motion::NONE,
    };

    /// Whether the samples are coded.
    pub(crate) fn there(&self) -> bool {
        self.log2 != 0
    }
}
