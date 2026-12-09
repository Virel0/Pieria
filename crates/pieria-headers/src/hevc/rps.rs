//! HEVC's short-term reference picture sets (ITU-T H.265, 7.3.7 and 7.4.8), as sequence
//! parameter sets and slice headers carry them, given in full or predicted from another set.

use pieria_bits::BitReader;
use pieria_core::Error;

use crate::invalid;

/// One picture of a short-term set: how far before or after the current picture it is in
/// output order, and whether the current picture may refer to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RpsEntry {
    /// `DeltaPocS0[ i ]` (negative) or `DeltaPocS1[ i ]` (positive): its picture order count
    /// less the current picture's, −2^15 to 2^15 − 1.
    pub delta_poc: i32,
    /// `UsedByCurrPicS0[ i ]` or `UsedByCurrPicS1[ i ]`.
    pub used_by_curr_pic: bool,
}

/// The syntax of a set predicted from another (`inter_ref_pic_set_prediction_flag` set).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InterRps {
    /// `delta_idx_minus1`: sent only in a slice header, 0 in a sequence parameter set.
    pub delta_idx_minus1: u8,
    /// `delta_rps_sign`.
    pub delta_rps_sign: bool,
    /// `abs_delta_rps_minus1`, 0 to 2^15 − 1.
    pub abs_delta_rps_minus1: u16,
    /// `used_by_curr_pic_flag[ j ]`, bit `j` for each of the source set's pictures and then
    /// one for `deltaRps` itself.
    pub used_by_curr_pic_flag: u32,
    /// `use_delta_flag[ j ]`, likewise; inferred set where not sent.
    pub use_delta_flag: u32,
}

/// A short-term reference picture set, `st_ref_pic_set( stRpsIdx )`: its pictures as 7.4.8
/// derives them, and the syntax it was predicted with, if it was.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ShortTermRps {
    /// The prediction, if the set was predicted from another; None if given in full.
    pub inter_ref_pic_set_prediction: Option<InterRps>,
    /// The pictures before the current one, nearest first: `NumNegativePics` of them.
    pub negative: Vec<RpsEntry>,
    /// The pictures after it, nearest first: `NumPositivePics` of them.
    pub positive: Vec<RpsEntry>,
}

impl ShortTermRps {
    /// `NumDeltaPocs`: how many pictures the set holds.
    pub fn num_delta_pocs(&self) -> usize {
        self.negative.len() + self.positive.len()
    }

    /// `delta_poc_s0_minus1[ i ]` as a set given in full would code it: the step from the
    /// picture before in the list (from the current picture, for the first).
    pub fn delta_poc_s0_minus1(&self) -> Vec<u16> {
        steps(&self.negative, -1)
    }

    /// `delta_poc_s1_minus1[ i ]` likewise.
    pub fn delta_poc_s1_minus1(&self) -> Vec<u16> {
        steps(&self.positive, 1)
    }
}

/// The steps between successive entries, less one, in the direction `sign`.
fn steps(entries: &[RpsEntry], sign: i32) -> Vec<u16> {
    let mut last = 0i32;
    entries
        .iter()
        .map(|e| {
            let step = sign * (e.delta_poc - last) - 1;
            last = e.delta_poc;
            u16::try_from(step).unwrap_or(0)
        })
        .collect()
}

/// Reads `st_ref_pic_set( idx )`: `sets` are the sets before it in the sequence parameter set,
/// all of them when it is a slice header's own (`in_slice`, `idx` equal to their count). A set
/// of more
/// than `max_pics` pictures (`sps_max_dec_pic_buffering_minus1` of the highest sub-layer, at
/// most 16), or reaching further than 2^15 pictures either way, is refused.
pub(crate) fn read(
    r: &mut BitReader<'_>,
    idx: usize,
    sets: &[ShortTermRps],
    in_slice: bool,
    max_pics: u8,
) -> Result<ShortTermRps, Error> {
    let max_pics = max_pics.min(16);
    let set = if idx != 0 && r.read_bit()? {
        predicted(r, idx, sets, in_slice)?
    } else {
        explicit(r, max_pics)?
    };
    if set.num_delta_pocs() > usize::from(max_pics) {
        return Err(invalid(
            "a short-term reference picture set larger than the buffer",
        ));
    }
    Ok(set)
}

/// A set given in full (7-63 to 7-70).
fn explicit(r: &mut BitReader<'_>, max_pics: u8) -> Result<ShortTermRps, Error> {
    let negatives = r.read_ue()?;
    let positives = r.read_ue()?;
    let max = u64::from(max_pics);
    if negatives > max || positives > max - negatives {
        return Err(invalid(
            "a short-term reference picture set larger than the buffer",
        ));
    }
    let mut read = |count: u64, sign: i32| -> Result<Vec<RpsEntry>, Error> {
        let mut poc = 0i32;
        let mut out = Vec::new();
        for _ in 0..count {
            let minus1 = r.read_ue()?;
            if minus1 > (1 << 15) - 1 {
                return Err(invalid("a reference picture more than 2^15 pictures away"));
            }
            let step = i32::try_from(minus1).unwrap_or(0) + 1;
            poc = within(poc + sign * step)?;
            out.push(RpsEntry {
                delta_poc: poc,
                used_by_curr_pic: r.read_bit()?,
            });
        }
        Ok(out)
    };
    let negative = read(negatives, -1)?;
    let positive = read(positives, 1)?;
    Ok(ShortTermRps {
        inter_ref_pic_set_prediction: None,
        negative,
        positive,
    })
}

/// A set predicted from an earlier one, derived as equations 7-61 and 7-62 do.
fn predicted(
    r: &mut BitReader<'_>,
    idx: usize,
    sets: &[ShortTermRps],
    in_slice: bool,
) -> Result<ShortTermRps, Error> {
    let delta_idx_minus1 = if in_slice {
        let delta = r.read_ue()?;
        usize::try_from(delta)
            .ok()
            .filter(|&d| d < idx)
            .ok_or(invalid(
                "a reference picture set predicted from before the first",
            ))?
    } else {
        0
    };
    let source = sets
        .get(idx.wrapping_sub(delta_idx_minus1 + 1))
        .ok_or(invalid(
            "a reference picture set predicted from before the first",
        ))?;
    let delta_rps_sign = r.read_bit()?;
    let abs = r.read_ue()?;
    if abs > (1 << 15) - 1 {
        return Err(invalid("a reference picture more than 2^15 pictures away"));
    }
    let delta_rps = (1 - 2 * i32::from(delta_rps_sign)) * (i32::try_from(abs).unwrap_or(0) + 1);
    let entries = source.num_delta_pocs();
    let (mut used, mut use_delta) = (0u32, 0u32);
    // Sets hold at most 16 pictures, so the flags fit in 17 bits.
    for j in 0..=entries.min(16) {
        let used_by_curr = r.read_bit()?;
        used |= u32::from(used_by_curr) << j;
        use_delta |= u32::from(used_by_curr || r.read_bit()?) << j;
    }
    let inter = InterRps {
        delta_idx_minus1: u8::try_from(delta_idx_minus1).unwrap_or(0),
        delta_rps_sign,
        abs_delta_rps_minus1: u16::try_from(abs).unwrap_or(0),
        used_by_curr_pic_flag: used,
        use_delta_flag: use_delta,
    };
    derive(source, delta_rps, inter)
}

/// Equations 7-61 and 7-62: the pictures of the source set moved by `deltaRps`, and `deltaRps`
/// itself, each kept where its `use_delta_flag` is set.
fn derive(source: &ShortTermRps, delta_rps: i32, inter: InterRps) -> Result<ShortTermRps, Error> {
    let n0 = source.negative.len();
    let own = source.num_delta_pocs();
    let flag = |mask: u32, j: usize| j < 32 && mask & (1 << j) != 0;
    let mut set = ShortTermRps {
        inter_ref_pic_set_prediction: Some(inter),
        ..ShortTermRps::default()
    };
    let push = |list: &mut Vec<RpsEntry>, poc: i32, j: usize| -> Result<(), Error> {
        if flag(inter.use_delta_flag, j) {
            list.push(RpsEntry {
                delta_poc: within(poc)?,
                used_by_curr_pic: flag(inter.used_by_curr_pic_flag, j),
            });
        }
        Ok(())
    };
    for (j, e) in source.positive.iter().enumerate().rev() {
        let poc = e.delta_poc + delta_rps;
        if poc < 0 {
            push(&mut set.negative, poc, n0 + j)?;
        }
    }
    if delta_rps < 0 {
        push(&mut set.negative, delta_rps, own)?;
    }
    for (j, e) in source.negative.iter().enumerate() {
        let poc = e.delta_poc + delta_rps;
        if poc < 0 {
            push(&mut set.negative, poc, j)?;
        }
    }
    for (j, e) in source.negative.iter().enumerate().rev() {
        let poc = e.delta_poc + delta_rps;
        if poc > 0 {
            push(&mut set.positive, poc, j)?;
        }
    }
    if delta_rps > 0 {
        push(&mut set.positive, delta_rps, own)?;
    }
    for (j, e) in source.positive.iter().enumerate() {
        let poc = e.delta_poc + delta_rps;
        if poc > 0 {
            push(&mut set.positive, poc, n0 + j)?;
        }
    }
    Ok(set)
}

/// A picture order count difference within −2^15 to 2^15 − 1.
fn within(delta: i32) -> Result<i32, Error> {
    if (-(1 << 15)..(1 << 15)).contains(&delta) {
        Ok(delta)
    } else {
        Err(invalid("a reference picture more than 2^15 pictures away"))
    }
}

#[cfg(test)]
mod tests;
