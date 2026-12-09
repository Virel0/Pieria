//! HEVC's scaling lists (ITU-T H.265, 7.3.4 and 7.4.5, tables 7-5 and 7-6), as sequence and
//! picture parameter sets carry them.

use pieria_bits::BitReader;
use pieria_core::Error;

use crate::invalid;

/// Table 7-6's default 8x8 list for intra prediction (matrixId 0 to 2), in coded order.
const DEFAULT_INTRA: [u8; 64] = [
    16, 16, 16, 16, 16, 16, 16, 16, 16, 16, 17, 16, 17, 16, 17, 18, 17, 18, 18, 17, 18, 21, 19, 20,
    21, 20, 19, 21, 24, 22, 22, 24, 24, 22, 22, 24, 25, 25, 27, 30, 27, 25, 25, 29, 31, 35, 35, 31,
    29, 36, 41, 44, 41, 36, 47, 54, 54, 47, 65, 70, 65, 88, 88, 115,
];

/// Table 7-6's default 8x8 list for inter prediction (matrixId 3 to 5), in coded order.
const DEFAULT_INTER: [u8; 64] = [
    16, 16, 16, 16, 16, 16, 16, 16, 16, 16, 17, 17, 17, 17, 17, 18, 18, 18, 18, 18, 18, 20, 20, 20,
    20, 20, 20, 20, 24, 24, 24, 24, 24, 24, 24, 24, 25, 25, 25, 25, 25, 25, 25, 28, 28, 28, 28, 28,
    28, 33, 33, 33, 33, 33, 41, 41, 41, 41, 54, 54, 54, 71, 71, 91,
];

/// Every scaling list a picture may use, `ScalingList[ sizeId ][ matrixId ][ i ]` after
/// prediction and defaults, each in the order the bitstream codes it (the up-right diagonal
/// scan of 6.5.3), as Vulkan Video's `StdVideoH265ScalingLists` and VA-API take them. The
/// matrices are intra Y, Cb, Cr then inter Y, Cb, Cr (table 7-4); the 32x32 size has only
/// luma's (matrixId 0 and 3): in 4:4:4, chroma's 32x32 factors come from the 16x16 lists
/// (equation 7-50).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScalingLists {
    /// The 4x4 lists (sizeId 0).
    pub list_4x4: [[u8; 16]; 6],
    /// The 8x8 lists (sizeId 1).
    pub list_8x8: [[u8; 64]; 6],
    /// The 16x16 lists (sizeId 2), each entry standing for a 2x2 block of factors.
    pub list_16x16: [[u8; 64]; 6],
    /// The 32x32 lists for intra and inter luma (sizeId 3), each entry a 4x4 block.
    pub list_32x32: [[u8; 64]; 2],
    /// The 16x16 lists' DC factors, `scaling_list_dc_coef_minus8[ 0 ][ matrixId ]` + 8.
    pub dc_16x16: [u8; 6],
    /// The 32x32 lists' DC factors, `scaling_list_dc_coef_minus8[ 1 ][ matrixId ]` + 8.
    pub dc_32x32: [u8; 2],
}

impl ScalingLists {
    /// The default lists of tables 7-5 and 7-6, used when scaling lists are enabled but no
    /// parameter set sends any.
    pub const DEFAULT: Self = Self {
        list_4x4: [[16; 16]; 6],
        list_8x8: [
            DEFAULT_INTRA,
            DEFAULT_INTRA,
            DEFAULT_INTRA,
            DEFAULT_INTER,
            DEFAULT_INTER,
            DEFAULT_INTER,
        ],
        list_16x16: [
            DEFAULT_INTRA,
            DEFAULT_INTRA,
            DEFAULT_INTRA,
            DEFAULT_INTER,
            DEFAULT_INTER,
            DEFAULT_INTER,
        ],
        list_32x32: [DEFAULT_INTRA, DEFAULT_INTER],
        dc_16x16: [16; 6],
        dc_32x32: [16; 2],
    };

    /// The list of size `size_id` (1 to 3) and matrix `matrix_id`, with its DC factor for sizes
    /// 2 and 3.
    fn list(&self, size_id: usize, matrix_id: usize) -> ([u8; 64], u8) {
        let at = |lists: &[[u8; 64]], dcs: &[u8], i: usize| {
            (
                lists.get(i).copied().unwrap_or([16; 64]),
                dcs.get(i).copied().unwrap_or(16),
            )
        };
        match size_id {
            1 => at(&self.list_8x8, &[], matrix_id),
            2 => at(&self.list_16x16, &self.dc_16x16, matrix_id),
            _ => at(&self.list_32x32, &self.dc_32x32, matrix_id / 3),
        }
    }

    fn set(&mut self, size_id: usize, matrix_id: usize, list: [u8; 64], dc: u8) {
        let put = |lists: &mut [[u8; 64]], dcs: &mut [u8], i: usize| {
            if let Some(l) = lists.get_mut(i) {
                *l = list;
            }
            if let Some(d) = dcs.get_mut(i) {
                *d = dc;
            }
        };
        match size_id {
            1 => put(&mut self.list_8x8, &mut [], matrix_id),
            2 => put(&mut self.list_16x16, &mut self.dc_16x16, matrix_id),
            _ => put(&mut self.list_32x32, &mut self.dc_32x32, matrix_id / 3),
        }
    }
}

/// Reads `scaling_list_data( )`, refusing a prediction from a list past the one being coded,
/// a DC factor outside 1 to 255 and a factor of 0.
pub(crate) fn read(r: &mut BitReader<'_>) -> Result<ScalingLists, Error> {
    let mut s = ScalingLists::DEFAULT;
    for size_id in 0..4usize {
        let step = if size_id == 3 { 3 } else { 1 };
        for matrix_id in (0..6usize).step_by(step) {
            if r.read_bit()? {
                explicit(r, &mut s, size_id, matrix_id)?;
            } else {
                predicted(r, &mut s, size_id, matrix_id)?;
            }
        }
    }
    Ok(s)
}

/// A list sent coefficient by coefficient (`scaling_list_pred_mode_flag` set).
fn explicit(
    r: &mut BitReader<'_>,
    s: &mut ScalingLists,
    size_id: usize,
    matrix_id: usize,
) -> Result<(), Error> {
    let mut next = 8i64;
    let mut dc = 16;
    if size_id > 1 {
        let minus8 = r.read_se()?;
        if !(-7..=247).contains(&minus8) {
            return Err(invalid("a scaling list DC factor outside 1 to 255"));
        }
        next = minus8 + 8;
        dc = u8::try_from(next).unwrap_or(16);
    }
    let count = if size_id == 0 { 16 } else { 64 };
    let mut list = [16u8; 64];
    for entry in list.iter_mut().take(count) {
        let delta = r.read_se()?;
        if !(-128..=127).contains(&delta) {
            return Err(invalid("a scaling list step outside −128 to 127"));
        }
        next = (next + delta + 256) % 256;
        if next == 0 {
            return Err(invalid("a scaling factor of 0"));
        }
        *entry = u8::try_from(next).unwrap_or(16);
    }
    if size_id == 0 {
        if let Some(l) = s.list_4x4.get_mut(matrix_id) {
            for (to, from) in l.iter_mut().zip(list) {
                *to = from;
            }
        }
    } else {
        s.set(size_id, matrix_id, list, dc);
    }
    Ok(())
}

/// A list copied from the default or an earlier list of its size (7-42, 7-43), its DC factor
/// with it.
fn predicted(
    r: &mut BitReader<'_>,
    s: &mut ScalingLists,
    size_id: usize,
    matrix_id: usize,
) -> Result<(), Error> {
    let delta = r.read_ue()?;
    let step = if size_id == 3 { 3 } else { 1 };
    let delta = usize::try_from(delta)
        .ok()
        .filter(|&d| d <= matrix_id / step)
        .ok_or(invalid("a scaling list predicted from past the first"))?;
    let from = if delta == 0 {
        ScalingLists::DEFAULT
    } else {
        *s
    };
    let reference = matrix_id - delta * step;
    if size_id == 0 {
        let list = from.list_4x4.get(reference).copied().unwrap_or([16; 16]);
        if let Some(l) = s.list_4x4.get_mut(matrix_id) {
            *l = list;
        }
    } else {
        let (list, dc) = from.list(size_id, reference);
        s.set(size_id, matrix_id, list, dc);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
