//! Exponents (ETSI TS 102 366, 7.2.7 to 7.2.10): each coefficient's exponent is its count of
//! leading zeros, up to 24. A set sent for several blocks takes the smallest of their
//! exponents in each bin, so every mantissa stays below 1; D25 and D45 share the smallest of
//! two or four bins; and differences between neighbours are held to ±2 by lowering exponents
//! (never raising them), first going up the spectrum, then down. What comes out is exactly what
//! the decoder will rebuild, so the encoder allocates bits and normalises mantissas with it.

use crate::allocation::BINS;
use crate::exponents::{MAX_EXPONENT, channel_groups, group_size};

/// The largest absolute exponent (4 bits).
const MAX_ABSOLUTE: u8 = 15;

/// Each coefficient's exponent, into `out`: 24 for zero, 0 for 1 and beyond.
pub(crate) fn extract(coefficients: &[f32], out: &mut [u8]) {
    for (e, &c) in out.iter_mut().zip(coefficients) {
        // A float's biased exponent `b` puts |c| in [2^(b − 127), 2^(b − 126)), so the
        // leading zeros of the fraction are 126 − b.
        let biased = (c.abs().to_bits() >> 23) as i32;
        *e = (126 - biased).clamp(0, i32::from(MAX_EXPONENT)) as u8;
    }
}

/// Room for a set's values: the absolute exponent and up to 84 groups of three, 253 in all,
/// rounded up.
pub(crate) const MAX_SLOTS: usize = 256;

/// What an exponent set belongs to, which decides what is sent with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
    /// A full-bandwidth channel out of coupling: `chbwcod` and `gainrng` are sent with a set.
    Full,
    /// A full-bandwidth channel in coupling, whose bins end where coupling starts: `gainrng`
    /// only.
    Coupled,
    /// The LFE channel: two groups, nothing else.
    Lfe,
    /// The coupling channel (6.1.3): its values start from an even reference (`cplabsexp`, sent
    /// halved) that no bin takes, then one value for every one, two or four of its bins, which
    /// come shifted down to start at 1.
    Coupling,
}

impl Role {
    /// The bits a set sends besides its absolute exponent and groups.
    pub(crate) fn extra_bits(self) -> u32 {
        match self {
            Self::Full => 8,
            Self::Coupled => 2,
            Self::Lfe | Self::Coupling => 0,
        }
    }

    /// The first value that stands for a bin: 1 for the coupling channel, whose first value is
    /// only a reference.
    pub(crate) fn first_bin(self) -> usize {
        usize::from(self == Self::Coupling)
    }
}

/// The values a channel's set takes for bins `0` to `end` under strategy `strategy` (1 to 3,
/// D15 to D45), from `raw`, the smallest of the blocks' own exponents: the absolute exponent,
/// then one value for every one, two or four bins, each the smallest of its bins, then held to
/// ±2 of its neighbours. Values past the last bin repeat the last one. Gives how many groups of
/// three follow the absolute exponent (the LFE channel's fixed two for `lfe`), and fills
/// `values` with them.
#[cfg(test)]
pub(crate) fn slots(
    raw: &[u8; BINS],
    end: usize,
    strategy: u8,
    lfe: bool,
    values: &mut [u8; MAX_SLOTS],
) -> usize {
    let role = if lfe { Role::Lfe } else { Role::Full };
    slots_as(raw, end, strategy, role, values)
}

/// [`slots`] for a set of any [`Role`]. For the coupling channel, `raw[0]` is left out and the
/// reference is the first value rounded down to even, so the first difference is 0 or 1.
pub(crate) fn slots_as(
    raw: &[u8; BINS],
    end: usize,
    strategy: u8,
    role: Role,
    values: &mut [u8; MAX_SLOTS],
) -> usize {
    let size = group_size(strategy).unwrap_or(1);
    let groups = if role == Role::Lfe {
        2
    } else {
        channel_groups(end, size)
    };
    let count = (3 * groups + 1).min(MAX_SLOTS);
    let end = end.clamp(1, BINS);
    let (first, rest) = values.split_at_mut(1);
    if let Some(f) = first.first_mut() {
        // The coupling channel's reference lowers nothing before it is chosen.
        *f = match role {
            Role::Coupling => MAX_EXPONENT,
            _ => raw[0].min(MAX_ABSOLUTE),
        };
    }
    let bins = raw.get(1..end).unwrap_or_default();
    let real = bins.len().div_ceil(size);
    match size {
        1 => {
            if let Some(to) = rest.get_mut(..bins.len()) {
                to.copy_from_slice(bins);
            }
        }
        2 => smallest::<2>(bins, rest),
        _ => smallest::<4>(bins, rest),
    }
    let last = values.get(real).copied().unwrap_or(0);
    if let Some(tail) = values.get_mut(real + 1..count) {
        tail.fill(last);
    }
    // Past the set, values that can't lower any in it.
    if let Some(tail) = values.get_mut(count..) {
        tail.fill(u8::MAX);
    }
    // Only as many values as the strategy can have are smoothed: up to 253, 127 or 64.
    match size {
        1 => limit_rises::<MAX_SLOTS>(values),
        2 => values.first_chunk_mut::<128>().map_or((), limit_rises),
        _ => values.first_chunk_mut::<64>().map_or((), limit_rises),
    }
    if role == Role::Coupling {
        values[0] = values[1] & !1;
    }
    groups
}

/// The smallest of each `N` of `bins`, the last perhaps fewer, into `out`.
fn smallest<const N: usize>(bins: &[u8], out: &mut [u8]) {
    let (whole, rest) = bins.as_chunks::<N>();
    let mut out = out.iter_mut();
    // The chunks lead, so the zip stops before taking a slot it has no chunk for.
    for (chunk, o) in whole.iter().zip(out.by_ref()) {
        *o = chunk.iter().fold(MAX_EXPONENT, |m, &e| m.min(e));
    }
    if let Some(o) = out.next()
        && !rest.is_empty()
    {
        *o = rest.iter().fold(MAX_EXPONENT, |m, &e| m.min(e));
    }
}

/// Lowers values so that none is more than 2 above the one before it, then none more than 2
/// above the one after it; both only lower values, so the first pass's limits still hold.
///
/// Going up, each value becomes the smallest of `x[j] + 2(i − j)` over the values `x[j]` up to
/// it, as one pass taking `min(x[i], v[i − 1] + 2)` would make it. That is found in steps that
/// each double how far back they look, every value of a step at once; a set's values are at
/// most 24, so none further back than 12 can matter, and four steps (looking back 1, 2, 4 and
/// 8, 15 in all) are enough. Going down is the same from the other end. Values past the set,
/// at 255, lower nothing in it.
fn limit_rises<const N: usize>(values: &mut [u8; N]) {
    fn up<const STEP: usize, const N: usize>(values: &mut [u8; N]) {
        let before = *values;
        let (_, later) = values.split_at_mut(STEP);
        for (v, &b) in later.iter_mut().zip(before.iter()) {
            *v = (*v).min(b.saturating_add(2 * STEP as u8));
        }
    }
    fn down<const STEP: usize, const N: usize>(values: &mut [u8; N]) {
        let after = *values;
        for (v, &a) in values.iter_mut().zip(after.iter().skip(STEP)) {
            *v = (*v).min(a.saturating_add(2 * STEP as u8));
        }
    }
    up::<1, N>(values);
    up::<2, N>(values);
    up::<4, N>(values);
    up::<8, N>(values);
    down::<1, N>(values);
    down::<2, N>(values);
    down::<4, N>(values);
    down::<8, N>(values);
}

/// Spreads `values` from [`slots`] over the bins they stand for, into `out`.
pub(crate) fn expand(values: &[u8; MAX_SLOTS], groups: usize, strategy: u8, out: &mut [u8; BINS]) {
    let size = group_size(strategy).unwrap_or(1);
    let count = (3 * groups + 1).min(MAX_SLOTS);
    let last = values.get(count - 1).copied().unwrap_or(0);
    out.fill(last);
    let (head, rest) = out.split_at_mut(1);
    if let Some(h) = head.first_mut() {
        *h = values[0];
    }
    for (chunk, &v) in rest.chunks_mut(size).zip(values.iter().take(count).skip(1)) {
        chunk.fill(v);
    }
}

/// The sum of the exponents [`expand`] would give bins `0` to `end`.
pub(crate) fn expanded_sum(values: &[u8; MAX_SLOTS], end: usize, strategy: u8) -> u32 {
    let size = group_size(strategy).unwrap_or(1);
    let end = end.clamp(1, BINS);
    let whole = (end - 1) / size;
    let part = (end - 1) % size;
    let sum: u32 = values
        .iter()
        .skip(1)
        .take(whole)
        .map(|&v| u32::from(v))
        .sum();
    let tail = values
        .get(whole + 1)
        .map_or(0, |&v| u32::from(v) * part as u32);
    u32::from(values[0]) + sum * size as u32 + tail
}

/// The exponents a channel's bins get under strategy `strategy` from `raw` ([`slots`] then
/// [`expand`]); gives the groups.
#[cfg(test)]
pub(crate) fn shape(
    raw: &[u8; BINS],
    end: usize,
    strategy: u8,
    lfe: bool,
    out: &mut [u8; BINS],
) -> usize {
    let role = if lfe { Role::Lfe } else { Role::Full };
    shape_as(raw, end, strategy, role, out)
}

/// [`shape`] for a set of any [`Role`].
pub(crate) fn shape_as(
    raw: &[u8; BINS],
    end: usize,
    strategy: u8,
    role: Role,
    out: &mut [u8; BINS],
) -> usize {
    let mut values = [0u8; MAX_SLOTS];
    let groups = slots_as(raw, end, strategy, role, &mut values);
    expand(&values, groups, strategy, out);
    groups
}

/// The absolute exponent and the 7-bit group codes of `groups` groups of a shaped set, as
/// they are written: each group three differences of −2 to +2, `25·a + 5·b + c` with each
/// offset by 2.
pub(crate) fn codes(
    exponents: &[u8; BINS],
    strategy: u8,
    groups: usize,
) -> (u8, impl Iterator<Item = u8> + '_) {
    let size = group_size(strategy).unwrap_or(1);
    let first = exponents.first().copied().unwrap_or(0);
    let mut previous = i32::from(first);
    let mut slots = (0..3 * groups).map(move |s| {
        let v = i32::from(exponents.get(1 + s * size).copied().unwrap_or(0));
        let diff = v - previous;
        previous = v;
        (diff + 2).clamp(0, 4) as u8
    });
    let groups = std::iter::from_fn(move || {
        let (a, b, c) = (slots.next()?, slots.next()?, slots.next()?);
        Some(25 * a + 5 * b + c)
    });
    (first, groups)
}

#[cfg(test)]
mod tests;
