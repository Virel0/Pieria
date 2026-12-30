//! The kernels of interpolation, written once over the instructions [`ops`](super::ops) names.

use super::Block;
use super::ops::*;
use super::window::Window;

/// A filter's six weights: the two nearest the sample less those beside them, and the outermost, which
/// the filters at odd eighths have as 0.
#[derive(Clone, Copy)]
struct Taps {
    near: Pair,
    far: Pair,
    ends: Pair,
    six: bool,
}

#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn taps([t0, t1, t2, t3, t4, t5]: &[i16; 6]) -> Taps {
    Taps {
        near: pair::<true>(*t2, -t1),
        far: pair::<true>(*t3, -t4),
        ends: pair::<false>(*t0, *t5),
        six: *t0 != 0,
    }
}

/// Sixteen samples, or eight if not `WIDE`, each between those of six vectors, the third and fourth
/// nearest it.
#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn between<const WIDE: bool>([a, b, c, d, e, f]: [V; 6], k: &Taps) -> V {
    // Each sum of two fits 16 bits, and so does all but the last added; that one may go past them
    // only where the sample is past 255 anyway.
    let mut low = plus(weighed::<true>(c, b, k.near), words(64));
    if k.six {
        low = plus(low, weighed::<false>(a, f, k.ends));
    }
    low = plus_held(low, weighed::<true>(d, e, k.far));
    if !WIDE {
        return scaled_down([low, low]);
    }
    let mut high = plus(weighed_high::<true>(c, b, k.near), words(64));
    if k.six {
        high = plus(high, weighed_high::<false>(a, f, k.ends));
    }
    scaled_down([low, plus_held(high, weighed_high::<true>(d, e, k.far))])
}

/// The bytes of row `i` from its byte `at` on: sixteen, or eight if not `WIDE`.
#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn part<const WIDE: bool, const N: usize>(from: &Window<&[u8], N>, i: usize, at: usize) -> V {
    if WIDE {
        load(from.part(i, at))
    } else {
        load8(from.part(i, at))
    }
}

/// [`super::interpolate`].
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
pub(super) fn interpolate(block: Block<'_>, ways: [bool; 2]) {
    let way = way(&block, ways);
    let from = (block.src, block.at, block.stride);
    let (to, at, stride, h) = (block.to, block.to_at, block.to_stride, way.lines);
    match block.size[0] {
        16 => {
            if let Some(mut to) = Window::<_, 16>::new(to, at, stride, h) {
                one::<true, 21, 16>(from, &way, |y, row| to.put(y, 0, bytes16(row)));
            }
        }
        8 => {
            if let Some(mut to) = Window::<_, 8>::new(to, at, stride, h) {
                one::<false, 13, 8>(from, &way, |y, row| to.put(y, 0, bytes8(row)));
            }
        }
        _ => {
            if let Some(mut to) = Window::<_, 4>::new(to, at, stride, h) {
                one::<false, 13, 8>(from, &way, |y, row| to.put(y, 0, bytes4(row)));
            }
        }
    }
}

/// [`super::interpolate_two`].
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
pub(super) fn interpolate_two([a, b]: [Block<'_>; 2], ways: [bool; 2]) {
    let way = way(&a, ways);
    let from = [(a.src, a.at, a.stride), (b.src, b.at, b.stride)];
    let h = way.lines;
    if a.size[0] == 8 {
        let to = Window::<_, 8>::new(a.to, a.to_at, a.to_stride, h);
        let and = Window::<_, 8>::new(b.to, b.to_at, b.to_stride, h);
        if let (Some(mut a), Some(mut b)) = (to, and) {
            two(from, &way, |y, row| {
                a.put(y, 0, bytes8(row));
                b.put(y, 0, bytes8_high(row));
            });
        }
    } else {
        let to = Window::<_, 4>::new(a.to, a.to_at, a.to_stride, h);
        let and = Window::<_, 4>::new(b.to, b.to_at, b.to_stride, h);
        if let (Some(mut a), Some(mut b)) = (to, and) {
            two(from, &way, |y, row| {
                let [first, _, second, _] = fours(row);
                a.put(y, 0, first);
                b.put(y, 0, second);
            });
        }
    }
}

/// The filters a block goes through, and the rows of its source they read.
struct Way {
    across: Option<Taps>,
    down: Option<Taps>,
    /// The rows of the block.
    lines: usize,
    /// How many rows before the block's first are read, and how many in all: two before and three after,
    /// or one and two where the outermost weigh nothing.
    over: usize,
    count: usize,
}

#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn way(block: &Block<'_>, [across, down]: [bool; 2]) -> Way {
    let lines = block.size[1];
    let outer = usize::from(block.down[0] != 0);
    let (over, more) = if down {
        (1 + outer, 3 + 2 * outer)
    } else {
        (0, 0)
    };
    Way {
        across: across.then(|| taps(block.across)),
        down: down.then(|| taps(block.down)),
        lines,
        over,
        count: lines + more,
    }
}

/// Hands each row of a block to `put`, more than 8 samples wide if `WIDE`. `M` are read of each line of
/// the source, a plane with the block's first sample and its stride, and `N` with those the filter
/// across needs.
#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn one<const WIDE: bool, const N: usize, const M: usize>(
    (plane, at, stride): (&[u8], usize, usize),
    way: &Way,
    put: impl FnMut(usize, V),
) {
    let at = at.wrapping_sub(way.over * stride);
    if way.across.is_some() {
        if let Some(from) = Window::<_, N>::over(plane, at.wrapping_sub(2), stride, way.count) {
            filtered::<WIDE>(
                way,
                |i, x| {
                    if x == 0 {
                        from.fetch_ahead(i);
                    }
                    part::<WIDE, N>(&from, i, x)
                },
                put,
            );
        }
    } else if let Some(from) = Window::<_, M>::over(plane, at, stride, way.count) {
        filtered::<WIDE>(
            way,
            |i, _| {
                from.fetch_ahead(i);
                part::<WIDE, M>(&from, i, 0)
            },
            put,
        );
    }
}

/// [`one`] of two blocks at most 8 samples wide at once, the second's in the last eight samples.
#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn two([a, b]: [(&[u8], usize, usize); 2], way: &Way, put: impl FnMut(usize, V)) {
    if way.across.is_some() {
        let from = [a, b].map(|(plane, at, stride)| {
            let at = at.wrapping_sub(way.over * stride + 2);
            Window::<_, 13>::over(plane, at, stride, way.count)
        });
        if let [Some(a), Some(b)] = from {
            filtered::<true>(
                way,
                |i, x| {
                    if x == 0 {
                        a.fetch_ahead(i);
                        b.fetch_ahead(i);
                    }
                    load_two(a.part(i, x), b.part(i, x))
                },
                put,
            );
        }
    } else {
        let from = [a, b].map(|(plane, at, stride)| {
            let at = at.wrapping_sub(way.over * stride);
            Window::<_, 8>::over(plane, at, stride, way.count)
        });
        if let [Some(a), Some(b)] = from {
            filtered::<true>(
                way,
                |i, _| {
                    a.fetch_ahead(i);
                    b.fetch_ahead(i);
                    load_two(a.row(i), b.row(i))
                },
                put,
            );
        }
    }
}

/// The filters across and down over the rows whose samples `from` gives, by the row and how far along it
/// they begin: each row of the block goes to `put` as it is made.
#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.1"))]
#[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
fn filtered<const WIDE: bool>(
    way: &Way,
    from: impl Fn(usize, usize) -> V,
    mut put: impl FnMut(usize, V),
) {
    let row = |i: usize| match &way.across {
        Some(k) => {
            let six = [
                from(i, 0),
                from(i, 1),
                from(i, 2),
                from(i, 3),
                from(i, 4),
                from(i, 5),
            ];
            between::<WIDE>(six, k)
        }
        None => from(i, 0),
    };
    // How many rows are read before the block's first can be made.
    let lead = way.count - way.lines;
    // The rows a filter reads are kept from one to the next.
    let [mut a, mut b, mut c, mut d, mut e] = [splat(0); 5];
    for i in 0..way.count {
        let f = row(i);
        if let Some(y) = i.checked_sub(lead) {
            let made = match &way.down {
                None => f,
                Some(k) if k.six => between::<WIDE>([a, b, c, d, e, f], k),
                Some(k) => between::<WIDE>([c, c, d, e, f, f], k),
            };
            put(y, made);
        }
        (a, b, c, d, e) = (b, c, d, e, f);
    }
}
