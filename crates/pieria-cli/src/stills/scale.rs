//! Resizing a plane of 8-bit samples on the processor, as ffmpeg's `scale` filter does by
//! default (`docs/observations/stills.md`): Keys' cubic with a = −0.6, stretched by the ratio
//! where the plane shrinks so every source sample counts, the edges repeated, output sample `i`
//! centred on source position `(i + ½) × ratio − ½`. Rows first, then columns, in fixed point.
//! Limited-range samples can be widened to full range on the way, as JFIF and ffmpeg's `gray`
//! want them: luma rounded to the nearest level, chroma rounded down, as ffmpeg's are.

/// Bits of a tap's weight: the taps of one sample add up to `1 << WEIGHT`.
const WEIGHT: u32 = 14;
/// Fraction bits kept between the two passes.
const BETWEEN: u32 = 7;

/// How a resized sample's value is mapped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Range {
    /// As it is.
    Same,
    /// Limited-range luma (16 to 235) widened to 0 to 255.
    LumaToFull,
    /// Limited-range chroma (16 to 240, centred on 128) widened to 0 to 255.
    ChromaToFull,
}

/// The taps of one output sample: the first source sample they cover and each one's weight.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Taps {
    first: usize,
    weights: Vec<i32>,
}

/// Keys' cubic convolution kernel with a = −0.6, ffmpeg's default for `bicubic`.
fn cubic(x: f64) -> f64 {
    const A: f64 = -0.6;
    let x = x.abs();
    if x < 1.0 {
        ((A + 2.0) * x - (A + 3.0)) * x * x + 1.0
    } else if x < 2.0 {
        ((A * x - 5.0 * A) * x + 8.0 * A) * x - 4.0 * A
    } else {
        0.0
    }
}

/// The taps of each of `to` samples made from `from`, edges repeated.
fn taps(from: usize, to: usize) -> Vec<Taps> {
    let ratio = from as f64 / to.max(1) as f64;
    let stretch = ratio.max(1.0);
    let reach = 2.0 * stretch;
    let last = from.saturating_sub(1) as f64;
    (0..to)
        .map(|i| {
            let centre = (i as f64 + 0.5) * ratio - 0.5;
            let low = (centre - reach).floor() + 1.0;
            let high = (centre + reach).ceil() - 1.0;
            let raw: Vec<(f64, f64)> = (0..=(high - low).max(0.0) as usize)
                .map(|k| {
                    let at = low + k as f64;
                    (at, cubic((at - centre) / stretch))
                })
                .collect();
            let sum: f64 = raw.iter().map(|(_, w)| w).sum();
            let first = low.clamp(0.0, last) as usize;
            let span = (high.clamp(0.0, last) as usize).saturating_sub(first) + 1;
            // Taps past an edge fold onto the edge's sample, which they repeat.
            let mut weights = vec![0.0; span];
            for (at, w) in raw {
                let place = at.clamp(0.0, last) as usize - first;
                if let Some(slot) = weights.get_mut(place) {
                    *slot += w / sum;
                }
            }
            Taps {
                first,
                weights: fixed(&weights),
            }
        })
        .collect()
}

/// Weights in fixed point that add up to exactly `1 << WEIGHT`, the rounding's remainder on
/// the largest.
fn fixed(weights: &[f64]) -> Vec<i32> {
    let one = f64::from(1_u32 << WEIGHT);
    let mut out: Vec<i32> = weights.iter().map(|w| (w * one).round() as i32).collect();
    let left = (1 << WEIGHT) - out.iter().sum::<i32>();
    let largest = weights
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))
        .map(|(i, _)| i);
    if let Some(w) = largest.and_then(|i| out.get_mut(i)) {
        *w += left;
    }
    out
}

/// `samples`, `width` by `height` row after row, resized to `to_width` by `to_height`, each
/// value mapped as `range` says.
pub(crate) fn resize(
    samples: &[u8],
    from: (usize, usize),
    to: (usize, usize),
    range: Range,
) -> Vec<u8> {
    sums(samples, from, to)
        .into_iter()
        .map(|sum| mapped(sum, range))
        .collect()
}

/// Values `width` by `height`, made a row at a time by `row` (which fills its buffer with that
/// row's values, at most `width` of them, none for a row there isn't), resized with
/// [`resize`]'s taps in floating point, nothing rounded. The rows are made and resized across on
/// up to `threads` threads, each output value summed in the same order whatever their number.
pub(crate) fn resize_rows(
    (width, height): (usize, usize),
    (to_width, to_height): (usize, usize),
    threads: usize,
    row: &(dyn Fn(usize, &mut Vec<f64>) + Sync),
) -> Vec<f64> {
    let one = f64::from(1_u32 << WEIGHT);
    let across = taps(width, to_width);
    let mut rows = vec![0.0; to_width * height];
    let per = height.div_ceil(threads.clamp(1, height.max(1))).max(1);
    let across = &across;
    // Each thread makes its share of the rows and resizes them across.
    let work = |first: usize, part: &mut [f64]| {
        let mut line = Vec::with_capacity(width);
        for (k, out) in part.chunks_mut(to_width.max(1)).enumerate() {
            line.clear();
            row(first + k, &mut line);
            for (o, t) in out.iter_mut().zip(across) {
                *o = apply(
                    t,
                    line.get(t.first..).unwrap_or_default().iter().copied(),
                    one,
                );
            }
        }
    };
    let mut parts = rows.chunks_mut((to_width * per).max(1)).enumerate();
    std::thread::scope(|scope| {
        let mine = parts.next();
        for (k, part) in parts {
            scope.spawn(move || work(k * per, part));
        }
        if let Some((_, part)) = mine {
            work(0, part);
        }
    });
    let mut out = vec![0.0; to_width * to_height];
    for (line, t) in out
        .chunks_mut(to_width.max(1))
        .zip(&taps(height, to_height))
    {
        for (x, o) in line.iter_mut().enumerate() {
            let column = rows.get(t.first * to_width + x..).unwrap_or_default();
            *o = apply(t, column.iter().step_by(to_width.max(1)).copied(), one);
        }
    }
    out
}

/// One output value of `t`'s taps over `line`, in floating point.
fn apply(t: &Taps, line: impl Iterator<Item = f64>, one: f64) -> f64 {
    t.weights
        .iter()
        .zip(line)
        .map(|(&w, v)| f64::from(w) / one * v)
        .sum()
}

/// Each resized sample, with `WEIGHT + BETWEEN` fraction bits.
fn sums(
    samples: &[u8],
    (width, height): (usize, usize),
    (to_width, to_height): (usize, usize),
) -> Vec<i64> {
    let across = taps(width, to_width);
    let down = taps(height, to_height);
    // Rows first: each source row needed, at the new width, with BETWEEN fraction bits.
    let mut rows = vec![0_i32; to_width * height];
    for (row, line) in rows
        .chunks_mut(to_width.max(1))
        .zip(samples.chunks(width.max(1)))
    {
        for (out, t) in row.iter_mut().zip(&across) {
            let src = line.get(t.first..).unwrap_or_default();
            let sum: i32 = t
                .weights
                .iter()
                .zip(src)
                .map(|(&w, &s)| w * i32::from(s))
                .sum();
            *out = (sum + (1 << (WEIGHT - BETWEEN - 1))) >> (WEIGHT - BETWEEN);
        }
    }
    let mut out = vec![0_i64; to_width * to_height];
    for (line, t) in out.chunks_mut(to_width.max(1)).zip(&down) {
        for (x, o) in line.iter_mut().enumerate() {
            *o = t
                .weights
                .iter()
                .zip(
                    rows.get(t.first * to_width + x..)
                        .unwrap_or_default()
                        .iter()
                        .step_by(to_width.max(1)),
                )
                .map(|(&w, &s)| i64::from(w) * i64::from(s))
                .sum();
        }
    }
    out
}

/// A resized sample, `sum` with `WEIGHT + BETWEEN` fraction bits, mapped to a byte: rounded to
/// the nearest, but widened chroma rounded down, as ffmpeg's are (`docs/observations/stills.md`).
fn mapped(sum: i64, range: Range) -> u8 {
    let bits = WEIGHT + BETWEEN;
    let half = 1_i64 << (bits - 1);
    let (offset, scale, centre, round) = match range {
        Range::Same => return ((sum + half) >> bits).clamp(0, 255) as u8,
        Range::LumaToFull => (16, (255, 219), 0, half),
        Range::ChromaToFull => (128, (255, 224), 128, 0),
    };
    let shifted = (sum - (offset << bits)) * scale.0 / scale.1 + (centre << bits);
    ((shifted + round) >> bits).clamp(0, 255) as u8
}

#[cfg(test)]
pub(crate) mod tests;
