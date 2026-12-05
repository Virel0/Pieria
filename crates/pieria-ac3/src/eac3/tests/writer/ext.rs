//! The writer's spectral extension and enhanced coupling fields (E.1.2.4), and what they change
//! of the rest: where coupling and channels end, and the rematrixing bands.

use super::{Rng, Spec, Writer};

/// What spectral extension a frame of the writer's uses, in every block and channel.
#[derive(Clone, Copy)]
pub(crate) struct SpxSpec {
    /// `spxstrtf`, `spxbegf` and `spxendf`.
    pub(crate) copy: usize,
    pub(crate) begf: usize,
    pub(crate) endf: usize,
    /// Whether to send a band structure (sub-bands of multiples of 3 join the band before)
    /// rather than use the default.
    pub(crate) own_structure: bool,
    /// `spxblnd`.
    pub(crate) blend: u32,
    /// `spxattencod` for every channel, if any.
    pub(crate) attenuation: Option<u32>,
}

impl SpxSpec {
    /// The sub-bands synthesis starts at and ends before.
    fn sub_bands(&self) -> (usize, usize) {
        let begin = if self.begf < 6 {
            self.begf + 2
        } else {
            self.begf * 2 - 3
        };
        let end = if self.endf < 3 {
            self.endf + 5
        } else {
            self.endf * 2 + 3
        };
        (begin, end)
    }

    /// The first bin made, where channels end.
    pub(crate) fn begin_bin(&self) -> usize {
        25 + 12 * self.sub_bands().0
    }

    fn bands(&self) -> usize {
        const DEFAULT: [bool; 18] = [
            false, false, false, false, false, false, false, false, true, false, true, false, true,
            false, true, false, true, false,
        ];
        let (begin, end) = self.sub_bands();
        1 + (begin + 1..end)
            .filter(|&s| {
                !if self.own_structure {
                    s % 3 == 0
                } else {
                    DEFAULT[s]
                }
            })
            .count()
    }
}

/// Enhanced coupling's sub-bands' first bins (table E.2.9).
const ECPL_START: [usize; 23] = [
    13, 19, 25, 31, 37, 49, 61, 73, 85, 97, 109, 121, 133, 145, 157, 169, 181, 193, 205, 217, 229,
    241, 253,
];

/// Enhanced coupling's first sub-band and the one after its last.
fn ecpl_sub_bands(spec: &Spec, (begf, endf): (usize, usize)) -> (usize, usize) {
    let begin = match begf {
        0..3 => begf * 2,
        3..13 => begf + 2,
        _ => begf * 2 - 10,
    };
    let end = match spec.spx {
        None => endf + 7,
        Some(s) if s.begf < 6 => s.begf + 5,
        Some(s) => s.begf * 2,
    };
    (begin, end)
}

/// Enhanced coupling bands: sub-bands from 9 up of multiples of 3 join the band before.
fn ecpl_bands(begin: usize, end: usize) -> usize {
    (begin..end)
        .filter(|&s| s == begin || s <= 8 || s % 3 != 0)
        .count()
}

/// The coupling channel's first bin and the bin after its last, if coupling is in use.
pub(crate) fn cpl_bins(spec: &Spec) -> Option<(usize, usize)> {
    let (begin, end, _) = spec.coupling?;
    if let Some(e) = spec.ecpl {
        let (b, e) = ecpl_sub_bands(spec, e);
        return Some((ECPL_START[b], ECPL_START[e]));
    }
    Some((37 + 12 * begin, 37 + 12 * cpl_end(spec, end)))
}

/// The standard coupling sub-band after the last, `cplendf` + 3, or as spectral extension
/// places it.
pub(crate) fn cpl_end(spec: &Spec, end: usize) -> usize {
    match spec.spx {
        None => end + 3,
        Some(s) if s.begf < 6 => s.begf + 1,
        Some(s) => 2 * s.begf - 4,
    }
}

/// The rematrixing bands in 2/0 mode (E.2.3.2).
pub(crate) fn rematrix_bands(spec: &Spec) -> usize {
    match (spec.coupling, spec.ecpl, spec.spx) {
        (Some(_), Some((begf, _)), _) => match begf {
            0..3 => begf,
            3..5 => 3,
            _ => 4,
        },
        (Some((0, ..)), None, _) => 2,
        (Some((1 | 2, ..)), None, _) => 3,
        (Some(_), None, _) => 4,
        (None, _, Some(s)) if s.begf < 2 => 3,
        _ => 4,
    }
}

/// `spxattene`'s fields in the audio frame.
pub(crate) fn attenuation(w: &mut Writer, spec: &Spec, full: usize) {
    if let Some(code) = spec.spx.and_then(|s| s.attenuation) {
        for _ in 0..full {
            w.flag(true);
            w.put(code, 5);
        }
    }
}

/// The spectral extension strategy (block 0) and coordinates (blocks 0 and 3).
pub(crate) fn spx(w: &mut Writer, spec: &Spec, rng: &mut Rng, blk: usize, full: usize) {
    if blk != 0 {
        w.flag(false); // spxstre
    }
    let Some(s) = spec.spx else {
        if blk == 0 {
            w.flag(false); // spxinu
        }
        return;
    };
    if blk == 0 {
        w.flag(true);
        if spec.acmod != 1 {
            (0..full).for_each(|_| w.flag(true));
        }
        w.put(s.copy as u32, 2);
        w.put(s.begf as u32, 3);
        w.put(s.endf as u32, 3);
        w.flag(s.own_structure);
        if s.own_structure {
            let (begin, end) = s.sub_bands();
            (begin + 1..end).for_each(|sub| w.flag(sub % 3 == 0));
        }
    }
    for _ in 0..full {
        if blk != 0 {
            w.flag(blk == 3); // spxcoe
        }
        if blk == 0 || blk == 3 {
            w.put(s.blend, 5);
            w.put(rng.below(4), 2);
            for _ in 0..s.bands() {
                w.put(rng.below(16), 4);
                w.put(rng.below(4), 2);
            }
        }
    }
}

/// Enhanced coupling's strategy (block 0) and amplitudes (blocks 0 and 3), every channel
/// coupled, the reserved fields written as zeros.
pub(crate) fn ecpl(w: &mut Writer, spec: &Spec, rng: &mut Rng, blk: usize, full: usize) {
    let Some((begf, endf)) = spec.ecpl else {
        return;
    };
    let (begin, end) = ecpl_sub_bands(spec, (begf, endf));
    if blk == 0 {
        w.flag(true); // ecplinu
        if spec.acmod != 2 {
            (0..full).for_each(|_| w.flag(true));
        }
        w.put(begf as u32, 4);
        if spec.spx.is_none() {
            w.put(endf as u32, 4);
        }
        w.flag(true); // ecplbndstrce
        for sub in (begin + 1).max(9)..end {
            w.flag(sub % 3 == 0);
        }
    }
    let bands = ecpl_bands(begin, end);
    w.flag(false); // reserved
    for ch in 0..full {
        let new = blk == 0 || blk == 3;
        if blk != 0 {
            w.flag(new); // ecplparam1e
            if ch > 0 {
                w.flag(false); // rsvdfieldse
            }
        }
        if new {
            (0..bands).for_each(|_| w.put(rng.below(32), 5));
        }
        if blk == 0 && ch > 0 {
            (0..9 * (bands - 1)).for_each(|_| w.flag(false)); // reserved
        }
        if ch > 0 {
            w.flag(false); // reserved
        }
    }
}
