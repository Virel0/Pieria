//! Writing a frame's coupling fields: the strategy in block 0, coordinates and phase flags, the
//! coupling channel's exponents and its leak values (ETSI TS 102 366, 4.3.3 for AC-3, E.1.2.4
//! for E-AC-3, which differ only in what E-AC-3 leaves implicit).

use super::super::writer::Sink;
use super::Frame;

/// The coupling strategy after `cplinu`: which channels, phase flags, the range and the band
/// structure.
pub(super) fn strategy(s: &mut impl Sink, cx: &Frame<'_>) {
    let (c, shape) = (&cx.a.cpl, cx.shape);
    let ac3 = cx.ac3();
    if !ac3 {
        s.flag(false); // ecplinu
    }
    // E-AC-3 couples both channels of 2/0 without saying so.
    if ac3 || shape.acmod != 2 {
        for ch in 0..shape.full {
            s.flag(c.has(ch));
        }
    }
    if shape.acmod == 2 {
        s.flag(c.phase_in_use);
    }
    let range = &c.range;
    s.put(range.begin as u32, 4);
    s.put(range.end.saturating_sub(3) as u32, 4);
    if ac3 {
        for sub in 1..range.sub_bands() {
            s.flag(range.joins(sub));
        }
    } else {
        // The bands are table E.1.12's, which E-AC-3 starts from.
        s.flag(false); // cplbndstrce
    }
}

/// Each coupled channel's coordinates and the phase flags, sent in block 0 and kept after.
pub(super) fn coordinates(s: &mut impl Sink, cx: &Frame<'_>, b: usize) {
    let (c, shape) = (&cx.a.cpl, cx.shape);
    let bands = c.range.band_count();
    for ch in (0..shape.full).filter(|&ch| c.has(ch)) {
        // E-AC-3's first coordinates of a frame are sent without saying so.
        if cx.ac3() || b > 0 {
            s.flag(b == 0); // cplcoe
        }
        if b > 0 {
            continue;
        }
        let co = c.coordinates.get(ch).copied().unwrap_or_default();
        s.put(u32::from(co.master), 2);
        for &(exponent, mantissa) in co.codes.iter().take(bands) {
            s.put(u32::from(exponent), 4);
            s.put(u32::from(mantissa), 4);
        }
    }
    if shape.acmod == 2 && c.phase_in_use && b == 0 {
        for &flag in c.phase.iter().take(bands) {
            s.flag(flag);
        }
    }
}

/// The coupling channel's exponents in block `b`, if it has new ones: `cplabsexp`, then the
/// groups.
pub(super) fn exponents(s: &mut impl Sink, cx: &Frame<'_>, b: usize) {
    let plan = &cx.a.cpl.plan;
    let strategy = plan.strategy.get(b).copied().unwrap_or(0);
    if strategy == 0 {
        return;
    }
    let (Some(exponents), Some(&groups)) = (plan.exponents.get(b), plan.groups.get(b)) else {
        return;
    };
    let (first, codes) = super::super::exponents::codes(exponents, strategy, groups);
    s.put(u32::from(first >> 1), 4);
    codes.for_each(|code| s.put(u32::from(code), 7));
}

/// The leak values: sent in block 0 (where E-AC-3 leaves `cplleake` implicit) and kept after.
pub(super) fn leak(s: &mut impl Sink, cx: &Frame<'_>, b: usize) {
    if cx.ac3() || b > 0 {
        s.flag(b == 0); // cplleake
    }
    if b == 0 {
        let (fast, slow) = super::super::coupling::LEAK;
        s.put(u32::from(fast), 3);
        s.put(u32::from(slow), 3);
    }
}
