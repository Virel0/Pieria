//! One granule and channel as it is coded: its bands in the stored order with the noise each may
//! take, and, once quantized, its values and every side information field.

use super::psycho::{LONG, SHORT};
use super::settings::Settings;
use crate::tables::scale::{SHORT_WIDTHS, SWITCHED_REGION0};

/// Where a band's scale factor is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Slot {
    /// Long band `b`; band 21 has none.
    Long(usize),
    /// Short band `b`, window `w`; band 12 has none.
    Short(usize, usize),
}

/// A band in the stored order.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Band {
    pub(crate) start: usize,
    pub(crate) end: usize,
    /// The noise energy it may take.
    pub(crate) allowed: f32,
    /// Its signal energy.
    pub(crate) energy: f32,
    pub(crate) slot: Slot,
}

/// The bands of one granule and channel, in the stored order.
#[derive(Debug, Clone)]
pub(crate) struct Bands {
    pub(crate) list: Vec<Band>,
    pub(crate) block_type: u8,
}

impl Bands {
    /// The bands of a long (`block_type` 0, 1 or 3) granule from each band's energy and
    /// allowed noise.
    pub(crate) fn long(
        block_type: u8,
        ranges: &[(usize, usize); LONG],
        energy: &[f32; LONG],
        allowed: &[f32; LONG],
        list: &mut Vec<Band>,
    ) -> Self {
        list.clear();
        for (b, ((&(start, end), &e), &a)) in ranges.iter().zip(energy).zip(allowed).enumerate() {
            list.push(Band {
                start,
                end,
                allowed: a,
                energy: e,
                slot: Slot::Long(b),
            });
        }
        Self {
            list: std::mem::take(list),
            block_type,
        }
    }

    /// The bands of a short granule, band by band, each band's three windows in turn, from each
    /// window's energies and allowed noise.
    pub(crate) fn short(
        ranges: &[(usize, usize); SHORT],
        energy: &[[f32; SHORT]; 3],
        allowed: &[[f32; SHORT]; 3],
        list: &mut Vec<Band>,
    ) -> Self {
        list.clear();
        for (b, &(lo, hi)) in ranges.iter().enumerate() {
            let width = hi - lo;
            for (w, (e, a)) in energy.iter().zip(allowed).enumerate() {
                let start = 3 * lo + w * width;
                list.push(Band {
                    start,
                    end: start + width,
                    allowed: a.get(b).copied().unwrap_or(0.0),
                    energy: e.get(b).copied().unwrap_or(0.0),
                    slot: Slot::Short(b, w),
                });
            }
        }
        Self {
            list: std::mem::take(list),
            block_type: 2,
        }
    }
}

/// Where in the stored order line `freq` of short window `w` is, at the tables' sample rate.
pub(crate) fn short_place(rate_table: usize, w: usize, freq: usize) -> usize {
    let widths = SHORT_WIDTHS.get(rate_table).unwrap_or(&SHORT_WIDTHS[0]);
    let mut lo = 0usize;
    for &width in widths {
        let width = usize::from(width);
        if freq < lo + width {
            return 3 * lo + w * width + (freq - lo);
        }
        lo += width;
    }
    freq
}

/// Where region 0 ends in a granule with window switching (block types 1 to 3).
pub(crate) fn switched_region0(settings: &Settings, block_type: u8) -> usize {
    let row = SWITCHED_REGION0
        .get(settings.rate_table())
        .unwrap_or(&SWITCHED_REGION0[0]);
    let kind = match block_type {
        2 => 2,
        3 => 1,
        _ => 0,
    };
    usize::from(row.get(kind).copied().unwrap_or(36))
}

/// A granule and channel, quantized: the values in the stored order and the side information.
#[derive(Debug, Clone)]
pub(crate) struct Coded {
    pub(crate) values: [i32; 576],
    pub(crate) global_gain: u8,
    pub(crate) block_type: u8,
    pub(crate) scalefac_scale: bool,
    pub(crate) preflag: bool,
    pub(crate) subblock_gain: [u8; 3],
    /// Long scale factors by band, or short ones by band and window.
    pub(crate) long: [u8; 22],
    pub(crate) short: [[u8; 3]; 13],
    pub(crate) scalefac_compress: u16,
    /// Scale factor bits (part 2).
    pub(crate) part2: u32,
    /// Huffman bits (part 3).
    pub(crate) part3: u32,
    pub(crate) big_values: u16,
    /// Where the count1 region ends.
    pub(crate) count1_end: usize,
    pub(crate) tables: [u8; 3],
    pub(crate) region0_count: u8,
    pub(crate) region1_count: u8,
    pub(crate) count1_table: bool,
}

impl Default for Coded {
    fn default() -> Self {
        Self {
            values: [0; 576],
            global_gain: 210,
            block_type: 0,
            scalefac_scale: false,
            preflag: false,
            subblock_gain: [0; 3],
            long: [0; 22],
            short: [[0; 3]; 13],
            scalefac_compress: 0,
            part2: 0,
            part3: 0,
            big_values: 0,
            count1_end: 0,
            tables: [0; 3],
            region0_count: 0,
            region1_count: 0,
            count1_table: false,
        }
    }
}

impl Coded {
    /// part2_3_length.
    pub(crate) fn bits(&self) -> u32 {
        self.part2 + self.part3
    }
}
