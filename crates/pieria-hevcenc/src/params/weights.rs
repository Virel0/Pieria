//! The weights a P picture of a fade is predicted by (ITU-T H.265, 7.3.6.3).

use pieria_videnc::bits::BitWriter;

use super::Header;
use crate::tone::Weight;

/// What a P picture's table of weights says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Weights {
    /// That there are none.
    Plain,
    /// Those of what a fade is predicted from, plane by plane.
    Fade([Weight; 3]),
}

impl Header {
    /// The weights of what the picture is predicted from, plane by plane, if it is a fade.
    pub(crate) fn fade(&self) -> Option<[Weight; 3]> {
        match self.weights {
            Some(Weights::Fade(planes)) => Some(planes),
            _ => None,
        }
    }

    /// `pred_weight_table( )` (7.3.6.3) of one picture.
    pub(super) fn weight_table(&self, w: &mut BitWriter) {
        let Some([luma, cb, cr]) = self.fade() else {
            w.ue(0);
            w.se(0);
            w.u(2, 0);
            return;
        };
        w.ue(luma.down);
        w.se(cb.down as i32 - luma.down as i32);
        w.u(2, 0b11);
        w.se(luma.by - (1 << luma.down));
        w.se(luma.add);
        for c in [cb, cr] {
            w.se(c.by - (1 << c.down));
            // Against what the weight does to the middle grey (7-56).
            w.se(c.add - 128 + ((128 * c.by) >> c.down));
        }
    }
}
