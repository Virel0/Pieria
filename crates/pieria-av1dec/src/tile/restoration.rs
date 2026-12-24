//! The loop restoration syntax (5.11.57, 5.11.58): what each restoration unit a superblock
//! holds the start of is filtered with.

use pieria_av1_tables::{
    SGR_PARAMS, SGRPROJ_XQD_MAX, SGRPROJ_XQD_MID, SGRPROJ_XQD_MIN, WIENER_TAPS_K, WIENER_TAPS_MAX,
    WIENER_TAPS_MID, WIENER_TAPS_MIN,
};

use super::Tile;
use crate::cdf;
use crate::ec::Symbols;
use crate::restore::{LrUnit, NONE, SGRPROJ, WIENER};
use crate::tools::Tool;
use crate::util::{at, put};

/// `SGRPROJ_PARAMS_BITS`, `SGRPROJ_PRJ_SUBEXP_K` and `SGRPROJ_PRJ_BITS`.
const SGRPROJ_PARAMS_BITS: u32 = 4;
const SGRPROJ_PRJ_SUBEXP_K: u32 = 4;
const SGRPROJ_PRJ_BITS: u32 = 7;
/// `SUPERRES_NUM`.
const SUPERRES_NUM: usize = 8;

/// `RefLrWiener` and `RefSgrXqd`: what the coefficients of a tile's next unit are coded
/// against, for each plane.
#[derive(Debug, Clone, Copy)]
pub(crate) struct LrRefs {
    wiener: [[[i8; 3]; 2]; 3],
    sgr_xqd: [[i8; 2]; 3],
}

impl Default for LrRefs {
    fn default() -> Self {
        Self {
            wiener: [[WIENER_TAPS_MID; 2]; 3],
            sgr_xqd: [SGRPROJ_XQD_MID; 3],
        }
    }
}

/// `inverse_recenter( r, v )`.
pub(crate) fn inverse_recenter(r: i32, v: i32) -> i32 {
    if v > 2 * r {
        v
    } else if v & 1 == 1 {
        r - ((v + 1) >> 1)
    } else {
        r + (v >> 1)
    }
}

impl<S: Symbols> Tile<'_, S> {
    /// `read_lr( r, c, bSize )` for the superblock at (`row`, `col`).
    pub(super) fn read_lr(&mut self, row: usize, col: usize) {
        let f = self.f;
        if f.hdr.allow_intrabc {
            return;
        }
        let sb4 = f.sb4;
        for plane in 0..f.num_planes {
            if f.restoration_type(plane) == NONE {
                continue;
            }
            let (sub_x, sub_y) = f.sub(plane);
            let unit_size = f.restoration_size(plane);
            let [unit_cols, unit_rows] = f.restoration_units(plane);
            let tall = 4 >> sub_y;
            let row_start = (row * tall).div_ceil(unit_size);
            let row_end = unit_rows.min(((row + sb4) * tall).div_ceil(unit_size));
            let size = &f.hdr.size;
            let (numerator, denominator) = if size.use_superres {
                (
                    (4 >> sub_x) * usize::from(size.superres_denom),
                    unit_size * SUPERRES_NUM,
                )
            } else {
                (4 >> sub_x, unit_size)
            };
            let col_start = (col * numerator).div_ceil(denominator);
            let col_end = unit_cols.min(((col + sb4) * numerator).div_ceil(denominator));
            for unit_row in row_start..row_end {
                for unit_col in col_start..col_end {
                    let unit = self.read_lr_unit(plane);
                    if let Some(grid) = self.to.lr.planes.get_mut(plane) {
                        grid.each(unit_col, unit_row, 1, 1, |u| *u = unit);
                    }
                }
            }
        }
    }

    /// `read_lr_unit( plane, unitRow, unitCol )`.
    fn read_lr_unit(&mut self, plane: usize) -> LrUnit {
        let kind = match self.f.restoration_type(plane) {
            WIENER => self.read(cdf::USE_WIENER, 0) as u8 * WIENER,
            SGRPROJ => self.read(cdf::USE_SGRPROJ, 0) as u8 * SGRPROJ,
            _ => {
                self.to.tools.hit(Tool::LrSwitchable);
                self.read(cdf::RESTORATION_TYPE, 0) as u8
            }
        };
        let mut unit = LrUnit {
            kind,
            ..LrUnit::default()
        };
        let mut refs = self.lr_refs;
        let (Some(wiener), Some(xqd)) = (refs.wiener.get_mut(plane), refs.sgr_xqd.get_mut(plane))
        else {
            return unit;
        };
        if kind == WIENER {
            for (coded, reference) in unit.wiener.iter_mut().zip(wiener) {
                // Chroma has no first coefficient: its filter has 5 taps.
                for j in usize::from(plane > 0)..3 {
                    let min = i32::from(at(&WIENER_TAPS_MIN, j));
                    let max = i32::from(at(&WIENER_TAPS_MAX, j));
                    let k = u32::from(at(&WIENER_TAPS_K, j));
                    let v = self.signed_subexp(min, max + 1, k, i32::from(at(reference, j))) as i8;
                    put(coded, j, v);
                    put(reference, j, v);
                }
            }
        } else if kind == SGRPROJ {
            unit.sgr_set = self.sym.literal(SGRPROJ_PARAMS_BITS) as u8;
            for i in 0..2 {
                let radius = at(&SGR_PARAMS, usize::from(unit.sgr_set) * 4 + i * 2);
                let min = i32::from(at(&SGRPROJ_XQD_MIN, i));
                let max = i32::from(at(&SGRPROJ_XQD_MAX, i));
                let v = if radius != 0 {
                    let reference = i32::from(at(xqd, i));
                    self.signed_subexp(min, max + 1, SGRPROJ_PRJ_SUBEXP_K, reference)
                } else if i == 1 {
                    ((1 << SGRPROJ_PRJ_BITS) - i32::from(xqd[0])).clamp(min, max)
                } else {
                    0
                };
                put(&mut unit.sgr_xqd, i, v as i8);
                put(xqd, i, v as i8);
            }
        }
        self.lr_refs = refs;
        unit
    }

    /// `decode_signed_subexp_with_ref_bool( low, high, k, r )`.
    fn signed_subexp(&mut self, low: i32, high: i32, k: u32, r: i32) -> i32 {
        let (mx, r) = (high - low, r - low);
        let v = self.subexp(mx, k);
        let x = if (r << 1) <= mx {
            inverse_recenter(r, v)
        } else {
            mx - 1 - inverse_recenter(mx - 1 - r, v)
        };
        x + low
    }

    /// `decode_subexp_bool( numSyms, k )`.
    fn subexp(&mut self, num_syms: i32, k: u32) -> i32 {
        let (mut i, mut mk) = (0u32, 0i32);
        // The loop ends by its fourth turn at the latest for the ranges read here; the
        // bound keeps it finite whatever is asked.
        for _ in 0..32 {
            let b2 = if i > 0 { k + i - 1 } else { k };
            let a = 1i32 << b2.min(24);
            if num_syms <= mk + 3 * a {
                return self.sym.non_symmetric((num_syms - mk).max(1) as u32) as i32 + mk;
            }
            if self.sym.literal(1) == 0 {
                return self.sym.literal(b2.min(24)) as i32 + mk;
            }
            i += 1;
            mk += a;
        }
        mk
    }
}

#[cfg(test)]
mod tests {
    use super::inverse_recenter;

    #[test]
    fn values_are_coded_by_their_distance_from_the_reference() {
        // Around 5: itself, then one below, one above, two below, and past twice the
        // reference the value itself.
        let around: Vec<i32> = (0..6).map(|v| inverse_recenter(5, v)).collect();
        assert_eq!(around, [5, 4, 6, 3, 7, 2]);
        assert_eq!(inverse_recenter(5, 10), 10);
        assert_eq!(inverse_recenter(5, 11), 11);
        assert_eq!(inverse_recenter(0, 3), 3);
    }
}
