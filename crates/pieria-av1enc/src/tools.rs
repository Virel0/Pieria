//! The in-loop filters a stream may use, each of which can be switched off to measure what it
//! gains, and the parameters one frame's header gives them.

use crate::cdef::{Cdef, Choices};
use crate::deblock::LoopFilter;
use crate::order::Order;
use crate::restore::Restoration;

/// Which in-loop filters frames use. [`crate::Encoder::new`] and [`crate::Gop::new`] start
/// with none, as earlier versions coded; [`Tools::ALL`] is what an app wants.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tools {
    /// The deblocking loop filter (7.14), its levels chosen for each frame.
    pub deblock: bool,
    /// CDEF (7.15), its strengths chosen for each frame and their set for each 64 × 64 block.
    pub cdef: bool,
    /// Loop restoration (7.17): the Wiener or self guided filter, or none, for each unit.
    pub restoration: bool,
}

impl Tools {
    /// No in-loop filter: every one is signalled off.
    pub const NONE: Self = Self {
        deblock: false,
        cdef: false,
        restoration: false,
    };
    /// Every in-loop filter the encoder has.
    pub const ALL: Self = Self {
        deblock: true,
        cdef: true,
        restoration: true,
    };
}

/// The in-loop filters' parameters of one frame: those of its header, and those its tile
/// codes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Filters {
    /// `loop_filter_params( )`.
    pub(crate) lf: LoopFilter,
    /// `cdef_params( )` and each 64 × 64 block's `cdef_idx`, if the sequence enables CDEF.
    pub(crate) cdef: Option<(Cdef, Choices)>,
    /// `lr_params( )` and every unit's filter, if the sequence enables loop restoration.
    pub(crate) lr: Option<Restoration>,
    /// The frame's place among the others, in a stream with order hints: what its header says
    /// of that, which the filters' parameters travel with.
    pub(crate) order: Option<Order>,
}

impl Filters {
    /// Whether the frame has a deblocking filter or CDEF to run.
    pub(crate) fn any(&self) -> bool {
        self.lf.level[0] != 0 || self.lf.level[1] != 0 || self.cdef.is_some()
    }
}
