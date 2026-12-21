//! Frame rates as fractions: the nearest fraction to an exact rate whose terms stay within a
//! bound, as ffprobe gives its rates (`docs/observations/frame-rates.md`).

/// The largest term of a rate worked out from an MP4 track's samples or a codec's timing, as
/// ffprobe gives them: a 32-bit signed integer's largest value.
pub(crate) const WIDE: u64 = i32::MAX as u64;

/// The largest term of a rate worked out from Matroska's `DefaultDuration`, as observed of
/// ffprobe: its terms stayed at 29,893 or below where the exact rate's next closer fraction
/// needed 31,222.
pub(crate) const MATROSKA: u64 = 30_000;

/// The fraction nearest `n / d` whose numerator and denominator are both at most `max`: `n / d`
/// in lowest terms where they fit, otherwise the closest of its continued fraction's convergents
/// and semiconvergents within `max`. `None` where `n` or `d` is 0 or nothing fits.
pub(crate) fn nearest(n: u128, d: u128, max: u64) -> Option<(u64, u64)> {
    if n == 0 || d == 0 {
        return None;
    }
    let max = u128::from(max);
    // The last two convergents, (numerator, denominator), the earlier first.
    let (mut before, mut last) = ((0u128, 1u128), (1u128, 0u128));
    let (mut a, mut b) = (n, d);
    while b != 0 {
        let q = a / b;
        (a, b) = (b, a % b);
        let next = (
            q.checked_mul(last.0)?.checked_add(before.0)?,
            q.checked_mul(last.1)?.checked_add(before.1)?,
        );
        if next.0 > max || next.1 > max {
            return closer_within(n, d, max, before, last, q);
        }
        (before, last) = (last, next);
    }
    terms(last)
}

/// The closer to `n / d` of the convergent `last` and the largest semiconvergent between it and
/// the next convergent (partial quotient `q`) that fits within `max`.
fn closer_within(
    n: u128,
    d: u128,
    max: u128,
    before: (u128, u128),
    last: (u128, u128),
    q: u128,
) -> Option<(u64, u64)> {
    // The most of `last` that fits on top of `before`, below `q`.
    let fits = |have: u128, step: u128| {
        max.checked_sub(have)
            .map_or(0, |room| room.checked_div(step).unwrap_or(q))
    };
    let t = fits(before.0, last.0).min(fits(before.1, last.1)).min(q);
    if t == 0 || last.1 == 0 {
        return terms(last).filter(|_| last.1 > 0);
    }
    let semi = (t * last.0 + before.0, t * last.1 + before.1);
    // |p/q - n/d| compared as |p*d - n*q| / q, the common factor 1/d left out.
    let off = |(p, k): (u128, u128)| {
        let gap = p.checked_mul(d)?.abs_diff(n.checked_mul(k)?);
        Some((gap, k))
    };
    let pick = match (off(semi), off(last)) {
        (Some((gs, ks)), Some((gl, kl))) => match (gs.checked_mul(kl), gl.checked_mul(ks)) {
            (Some(s), Some(l)) if s < l => semi,
            _ => last,
        },
        _ => last,
    };
    terms(pick)
}

fn terms((p, k): (u128, u128)) -> Option<(u64, u64)> {
    Some((u64::try_from(p).ok()?, u64::try_from(k).ok()?))
}

#[cfg(test)]
mod tests;
