//! The code tables only interlaced field pictures use (clauses 11.3 and 11.4), built once.

use super::{field_modes as m, mv_two as v};
use crate::vlc::Vlc;

/// The tables of interlaced field pictures.
#[derive(Debug)]
pub(crate) struct FieldTables {
    /// Two-reference motion vectors, by `IMVTAB`.
    pub(crate) mv_two_ref: [Vlc; 8],
    /// Macroblock modes of Mixed-MV pictures, by `MBMODETAB`.
    pub(crate) mode_mixed: [Vlc; 8],
    /// Macroblock modes of 1-MV pictures, by `MBMODETAB`.
    pub(crate) mode: [Vlc; 8],
}

pub(super) fn build() -> FieldTables {
    macro_rules! t {
        ($m:ident, $($c:ident $l:ident),+) => {
            [$(Vlc::new(&$m::$c, &$m::$l)),+]
        };
    }
    FieldTables {
        mv_two_ref: t!(
            v,
            MV_TWO_REF0_CODES MV_TWO_REF0_LENS,
            MV_TWO_REF1_CODES MV_TWO_REF1_LENS,
            MV_TWO_REF2_CODES MV_TWO_REF2_LENS,
            MV_TWO_REF3_CODES MV_TWO_REF3_LENS,
            MV_TWO_REF4_CODES MV_TWO_REF4_LENS,
            MV_TWO_REF5_CODES MV_TWO_REF5_LENS,
            MV_TWO_REF6_CODES MV_TWO_REF6_LENS,
            MV_TWO_REF7_CODES MV_TWO_REF7_LENS
        ),
        mode_mixed: t!(
            m,
            FIELD_MODE_MIXED0_CODES FIELD_MODE_MIXED0_LENS,
            FIELD_MODE_MIXED1_CODES FIELD_MODE_MIXED1_LENS,
            FIELD_MODE_MIXED2_CODES FIELD_MODE_MIXED2_LENS,
            FIELD_MODE_MIXED3_CODES FIELD_MODE_MIXED3_LENS,
            FIELD_MODE_MIXED4_CODES FIELD_MODE_MIXED4_LENS,
            FIELD_MODE_MIXED5_CODES FIELD_MODE_MIXED5_LENS,
            FIELD_MODE_MIXED6_CODES FIELD_MODE_MIXED6_LENS,
            FIELD_MODE_MIXED7_CODES FIELD_MODE_MIXED7_LENS
        ),
        mode: t!(
            m,
            FIELD_MODE0_CODES FIELD_MODE0_LENS,
            FIELD_MODE1_CODES FIELD_MODE1_LENS,
            FIELD_MODE2_CODES FIELD_MODE2_LENS,
            FIELD_MODE3_CODES FIELD_MODE3_LENS,
            FIELD_MODE4_CODES FIELD_MODE4_LENS,
            FIELD_MODE5_CODES FIELD_MODE5_LENS,
            FIELD_MODE6_CODES FIELD_MODE6_LENS,
            FIELD_MODE7_CODES FIELD_MODE7_LENS
        ),
    }
}
