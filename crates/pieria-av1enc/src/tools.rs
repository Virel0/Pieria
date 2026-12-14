//! The in-loop filters a stream may use, each of which can be switched off to measure what it
//! gains, and the parameters one frame's header gives them.

use crate::cdef::Cdef;
use crate::deblock::LoopFilter;

/// Which in-loop filters frames use. [`crate::Encoder::new`] and [`crate::Gop::new`] start
/// with none, as earlier versions coded; [`Tools::ALL`] is what an app wants.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tools {
    /// The deblocking loop filter (7.14), its levels chosen for each frame.
    pub deblock: bool,
    /// CDEF (7.15), its strengths chosen for each frame and their set for each 64 × 64 block.
    pub cdef: bool,
}

impl Tools {
    /// No in-loop filter: every one is signalled off.
    pub const NONE: Self = Self {
        deblock: false,
        cdef: false,
    };
    /// Every in-loop filter the encoder has.
    pub const ALL: Self = Self {
        deblock: true,
        cdef: true,
    };
}

/// The filter parameters of one frame's header.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Filters {
    /// `loop_filter_params( )`.
    pub(crate) lf: LoopFilter,
    /// `cdef_params( )`, if the sequence enables CDEF.
    pub(crate) cdef: Option<Cdef>,
}
