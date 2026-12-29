//! Where a block's prediction starts in a reference frame, which may have another size (the
//! motion vector scaling process, 7.11.3.3), and which of its lines the prediction reads.

use super::InterCall;
use crate::frame::{FrameCtx, Mv};
use crate::util::{at, round2_signed};

/// `REF_SCALE_SHIFT`, `SUBPEL_BITS` and `SCALE_SUBPEL_BITS`.
const REF_SCALE_SHIFT: u32 = 14;
const SUBPEL_BITS: u32 = 4;
pub(crate) const SCALE_SUBPEL_BITS: u32 = 10;

/// Where a prediction lies in its plane and how the plane is subsampled, with the last
/// sample of the reference plane each way.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Geometry {
    pub(crate) x: usize,
    pub(crate) y: usize,
    pub(crate) w: usize,
    pub(crate) h: usize,
    pub(crate) sub_x: usize,
    pub(crate) sub_y: usize,
    pub(crate) last_x: usize,
    pub(crate) last_y: usize,
}

impl Geometry {
    /// For the block `call` describes, in a plane subsampled by `sub_x` and `sub_y`, from a
    /// reference of `width` by `height` luma samples.
    pub(super) fn of(
        call: &InterCall,
        (sub_x, sub_y): (usize, usize),
        [width, height]: [usize; 2],
    ) -> Self {
        Self {
            x: call.x,
            y: call.y,
            w: call.w,
            h: call.h,
            sub_x,
            sub_y,
            last_x: ((width + sub_x) >> sub_x).saturating_sub(1),
            last_y: ((height + sub_y) >> sub_y).saturating_sub(1),
        }
    }
}

/// Where a block's prediction starts in a reference plane, in 1/1024 of a sample, and how
/// far a sample of the frame steps there (7.11.3.3).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Scaled {
    pub(super) start_x: i64,
    pub(super) start_y: i64,
    pub(super) step_x: i64,
    pub(super) step_y: i64,
}

impl FrameCtx<'_> {
    /// `xScale` and `yScale` for a reference of `size` (its upscaled width and its height).
    fn scales(&self, size: [usize; 2]) -> [i64; 2] {
        let frame = [
            self.hdr.size.frame_width as i64,
            self.hdr.size.frame_height as i64,
        ];
        [0, 1].map(|i| {
            let (reference, own) = (at(&size, i) as i64, at(&frame, i).max(1));
            if reference == own {
                // As most are, which spares the division.
                return 1 << REF_SCALE_SHIFT;
            }
            ((reference << REF_SCALE_SHIFT) + own / 2) / own
        })
    }

    /// `is_scaled( refFrame )`.
    pub(crate) fn is_scaled(&self, reference: i8) -> bool {
        self.reference(reference)
            .is_some_and(|r| self.scales(r.size()) != [1 << REF_SCALE_SHIFT; 2])
    }

    /// The motion vector scaling process: where the prediction of the block at (`x`, `y`) of
    /// plane `plane` starts in a reference of `size`, for vector `mv`.
    pub(super) fn scale_mv(
        &self,
        plane: usize,
        size: [usize; 2],
        x: usize,
        y: usize,
        mv: Mv,
    ) -> Scaled {
        let [x_scale, y_scale] = self.scales(size);
        let (sub_x, sub_y) = self.sub(plane);
        let half = 1i64 << (SUBPEL_BITS - 1);
        let orig_x = ((x as i64) << SUBPEL_BITS) + ((2 * i64::from(mv[1])) >> sub_x) + half;
        let orig_y = ((y as i64) << SUBPEL_BITS) + ((2 * i64::from(mv[0])) >> sub_y) + half;
        let base_x = orig_x * x_scale - (half << REF_SCALE_SHIFT);
        let base_y = orig_y * y_scale - (half << REF_SCALE_SHIFT);
        let off = (1i64 << (SCALE_SUBPEL_BITS - SUBPEL_BITS)) / 2;
        let down = REF_SCALE_SHIFT + SUBPEL_BITS - SCALE_SUBPEL_BITS;
        Scaled {
            start_x: round2_signed(base_x, down) + off,
            start_y: round2_signed(base_y, down) + off,
            step_x: round2_signed(x_scale, REF_SCALE_SHIFT - SCALE_SUBPEL_BITS),
            step_y: round2_signed(y_scale, REF_SCALE_SHIFT - SCALE_SUBPEL_BITS),
        }
    }
}

impl Scaled {
    /// How many rows of the reference plane from its first the block's prediction reads.
    pub(super) fn reach(&self, g: &Geometry) -> usize {
        let last = (self.start_y + (g.h as i64 - 1) * self.step_y) >> SCALE_SUBPEL_BITS;
        // The filters read four rows below a sample's own.
        g.rows_to(last + 4)
    }
}

impl Geometry {
    /// How many rows of the reference plane there are down to row `y`, or to its last.
    pub(super) fn rows_to(&self, y: i64) -> usize {
        y.clamp(0, self.last_y as i64) as usize + 1
    }
}
