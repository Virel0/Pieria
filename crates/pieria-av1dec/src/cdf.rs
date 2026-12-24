//! The CDFs a tile reads its symbols with (8.2.2, 8.3.2): every array the specification names,
//! held one after another in one buffer, so a frame's CDFs are saved, loaded and copied for a
//! tile as a whole. A [`Table`] says where an array lies and how long each of its CDFs is.

use pieria_av1_tables::{COEFF_DEFAULTS, CoeffDefaults, cdf_intra as intra};

mod layout;

pub(crate) use layout::*;

/// One of the specification's CDF arrays: `count` CDFs of `len` entries each (the last entry
/// counts the symbols read), from `start` in the buffer.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Table {
    start: usize,
    len: usize,
    count: usize,
}

impl Table {
    /// The first array: `count` CDFs of `len` entries.
    const fn first(len: usize, count: usize) -> Self {
        Self {
            start: 0,
            len,
            count,
        }
    }

    /// The array after this one.
    const fn then(self, len: usize, count: usize) -> Self {
        Self {
            start: self.start + self.len * self.count,
            len,
            count,
        }
    }

    /// Where the array ends.
    const fn end(self) -> usize {
        self.start + self.len * self.count
    }
}

/// A frame's or a tile's CDFs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Cdfs {
    values: Vec<u16>,
}

impl Cdfs {
    /// The default CDFs: `init_non_coeff_cdfs( )` and `init_coeff_cdfs( )` for `base_q_idx`.
    pub(crate) fn new(base_q_idx: u8) -> Self {
        let mut cdfs = Self {
            values: vec![0; TOTAL],
        };
        for &(table, defaults) in NON_COEFF {
            cdfs.fill(table, defaults);
        }
        // The motion vector CDFs are held for each `MvCtx`, and where the default table has
        // one CDF for both components, for each component.
        for &(table, defaults) in MV {
            cdfs.repeat(table, defaults);
        }
        cdfs.repeat(DELTA_LF_MULTI, &intra::DELTA_LF);
        cdfs.init_coeffs(base_q_idx);
        cdfs
    }

    /// `init_coeff_cdfs( )`: the coefficient CDFs' defaults for `base_q_idx`.
    pub(crate) fn init_coeffs(&mut self, base_q_idx: u8) {
        let q = match base_q_idx {
            0..=20 => 0,
            21..=60 => 1,
            61..=120 => 2,
            _ => 3,
        };
        let Some(d) = COEFF_DEFAULTS.get(q) else {
            return;
        };
        for (table, defaults) in coeff_tables(d) {
            self.fill(table, defaults);
        }
    }

    fn copy(&mut self, start: usize, defaults: &[u16]) {
        if let Some(to) = self.values.get_mut(start..start + defaults.len()) {
            to.copy_from_slice(defaults);
        }
    }

    /// Fills `table` with copies of `defaults`.
    fn repeat(&mut self, table: Table, defaults: &[u16]) {
        let end = table.end();
        if let Some(to) = self.values.get_mut(table.start..end) {
            for chunk in to.chunks_exact_mut(defaults.len().max(1)) {
                chunk.copy_from_slice(defaults);
            }
        }
    }

    fn fill(&mut self, table: Table, defaults: &[u16]) {
        debug_assert_eq!(table.len * table.count, defaults.len());
        self.copy(table.start, defaults);
    }

    /// CDF `index` of `table`; the last one for an index past it, so a wrong context can't
    /// reach another array.
    #[inline]
    pub(crate) fn get(&mut self, table: Table, index: usize) -> &mut [u16] {
        let at = table.start + index.min(table.count - 1) * table.len;
        self.values.get_mut(at..at + table.len).unwrap_or_default()
    }

    /// CDF `index` of `table`, to read.
    #[inline]
    pub(crate) fn peek(&self, table: Table, index: usize) -> &[u16] {
        let at = table.start + index.min(table.count - 1) * table.len;
        self.values.get(at..at + table.len).unwrap_or_default()
    }

    /// The CDFs of `coeff_base` for `base_ctx` (the transform size's context and the plane's)
    /// and those of `coeff_br` for `br_ctx`, each by the coefficient's context.
    pub(crate) fn levels(
        &mut self,
        base_ctx: usize,
        br_ctx: usize,
    ) -> (&mut [[u16; 5]], &mut [[u16; 5]]) {
        // The two arrays lie one after the other.
        let (base, br) = self
            .values
            .split_at_mut_checked(COEFF_BR.start)
            .unwrap_or_default();
        let part = |table: Table, contexts: usize, ctx: usize| {
            let from = ctx * contexts * table.len;
            from..from + contexts * table.len
        };
        let base = base.get_mut(COEFF_BASE.start..).unwrap_or_default();
        let base = base.get_mut(part(COEFF_BASE, 42, base_ctx));
        let br = br.get_mut(part(COEFF_BR, 21, br_ctx));
        (
            base.unwrap_or_default().as_chunks_mut().0,
            br.unwrap_or_default().as_chunks_mut().0,
        )
    }

    /// Sets every CDF's count of symbols to 0.
    pub(crate) fn clear_counts(&mut self) {
        for table in ALL {
            for i in 0..table.count {
                if let Some(count) = self
                    .values
                    .get_mut(table.start + i * table.len + table.len - 1)
                {
                    *count = 0;
                }
            }
        }
    }
}

/// The coefficient arrays with their defaults for one quantizer context.
fn coeff_tables(d: &CoeffDefaults) -> [(Table, &'static [u16]); 13] {
    [
        (TXB_SKIP, d.txb_skip),
        (EOB_PT_16, d.eob_pt_16),
        (EOB_PT_32, d.eob_pt_32),
        (EOB_PT_64, d.eob_pt_64),
        (EOB_PT_128, d.eob_pt_128),
        (EOB_PT_256, d.eob_pt_256),
        (EOB_PT_512, d.eob_pt_512),
        (EOB_PT_1024, d.eob_pt_1024),
        (EOB_EXTRA, d.eob_extra),
        (DC_SIGN, d.dc_sign),
        (COEFF_BASE_EOB, d.coeff_base_eob),
        (COEFF_BASE, d.coeff_base),
        (COEFF_BR, d.coeff_br),
    ]
}

#[cfg(test)]
mod tests;
