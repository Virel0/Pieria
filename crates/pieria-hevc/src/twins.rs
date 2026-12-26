//! The vector code beside its twins in plain Rust, for the `hevc_simd` fuzz target to compare
//! and for timing one against the other (see `docs/decisions/simd.md`). Not part of the
//! crate's interface. Each function runs the vector code where `vector` is set and the
//! processor has the instructions, and the twin otherwise.

use crate::deblock::edge::{self, Edge, Place, Rules};
use crate::inter::interp::{self, Source, Taps};
use crate::inter::put::{self, Explicit, Target};
use crate::inter::{CHROMA, LUMA};
use crate::plane::Sample;
use crate::transform::{self, Kind, stage as twin};
use crate::{intra, output, sao, simd};

/// What an interpolation filter reads.
#[derive(Debug, Clone, Copy)]
pub enum From<'a> {
    /// Bytes to filter across.
    AcrossBytes(&'a [u8]),
    /// The same to filter down.
    DownBytes(&'a [u8]),
    /// Samples of 10 bits, none above 1023, to filter across.
    Across(&'a [u16]),
    /// The same to filter down.
    Down(&'a [u16]),
    /// What a filter across left, to filter down.
    Again(&'a [i16]),
}

/// Runs `$body` with `$t` the taps' array.
macro_rules! with {
    ($taps:expr, $t:ident => $body:expr) => {
        match $taps {
            Taps::Eight($t) => $body,
            Taps::Four($t) => $body,
        }
    };
}

/// Filters the `wh` samples, even numbers of at most 64, from place `at` of `from`, whose lines
/// are `stride` apart, into `out`: with luma's filter `fraction` (1 to 3), or from 4 on
/// chroma's `fraction` - 3 (1 to 7). `from` must hold every sample the filter reads.
pub fn filter(
    vector: bool,
    from: From<'_>,
    [at, stride]: [usize; 2],
    wh: [usize; 2],
    fraction: usize,
    out: &mut [i16],
) {
    let filter = LUMA.iter().chain(CHROMA.iter().skip(1)).nth(fraction);
    let taps = Taps::of(filter.unwrap_or(&[0; 8]));
    with!(&taps, t => match (from, vector) {
        (From::AcrossBytes(data), true) => {
            simd::across_bytes(Source { data, at, stride }, wh, t, out);
        }
        (From::AcrossBytes(data), _) => {
            interp::across(Source { data, at, stride }, wh, t, 0, out);
        }
        (From::DownBytes(data), true) => {
            simd::down_bytes(Source { data, at, stride }, wh, t, out);
        }
        (From::DownBytes(data), _) => interp::down(Source { data, at, stride }, wh, t, 0, out),
        (From::Across(data), true) => simd::across_words(Source { data, at, stride }, wh, t, 2, out),
        (From::Across(data), _) => interp::across(Source { data, at, stride }, wh, t, 2, out),
        (From::Down(data), true) => simd::down_words(Source { data, at, stride }, wh, t, 2, out),
        (From::Down(data), _) => interp::down(Source { data, at, stride }, wh, t, 2, out),
        (From::Again(data), true) => simd::down_again(Source { data, at, stride }, wh, t, out),
        (From::Again(data), _) => interp::down_again(Source { data, at, stride }, wh, t, out),
    });
}

/// Transforms the first `columns` columns of the block `input`, `n` (4, 8, 16 or 32) by `n`,
/// whose lines past the first `used` are zero, by the inverse DCT or, where `sine` is set, for
/// an `n` of 4, the inverse DST. Each column becomes a line of `out`, rounded by `shift`; what
/// the lines past `columns` are left with may differ.
pub fn stage(
    vector: bool,
    sine: bool,
    input: &[i16],
    n: usize,
    [used, columns]: [usize; 2],
    shift: u32,
    out: &mut [i16],
) {
    let kind = if sine { Kind::Dst } else { Kind::Dct };
    if vector {
        simd::stage(kind, input, n, [used, columns], shift, out);
    } else {
        twin::run(kind, input, n, [used, columns], shift, out);
    }
}

/// A step that writes samples, and what it takes. Samples are of 8 bits where the step runs on
/// bytes, and of 10 where it doesn't.
#[derive(Debug, Clone, Copy)]
pub enum Step<'a> {
    /// Filters the edge of eight luma samples whose first past it is at place `at` of lines
    /// `stride` apart: `down` the lines or across them, with each half's β, tC and sides (P, Q)
    /// to keep.
    LumaEdge {
        /// Where the edge lies.
        at: [usize; 2],
        /// Whether it is between two lines.
        down: bool,
        /// β of each half, 0 to leave it alone.
        beta: [i16; 2],
        /// tC of each half.
        tc: [i16; 2],
        /// The sides to keep of each half.
        keep: [[bool; 2]; 2],
    },
    /// The same for an edge of four chroma samples.
    ChromaEdge {
        /// Where the edge lies.
        at: [usize; 2],
        /// Whether it is between two lines.
        down: bool,
        /// tC.
        tc: i16,
        /// The sides to keep.
        keep: [bool; 2],
    },
    /// Predicts a block of 4, 8, 16 or 32 samples a side, as many as there is room for, from
    /// `refs` at `angle` (-32 to 32), lines and columns `swapped` or not.
    Angular {
        /// The neighbours, from the 32nd before the corner on.
        refs: &'a [u16; 97],
        /// `intraPredAngle`.
        angle: i32,
        /// Whether the mode is a horizontal one.
        swapped: bool,
    },
    /// Writes lines of `w` samples from one prediction or two, with weights and offsets.
    Weighted {
        /// The predictions, as long as each other.
        from: [&'a [i16]; 2],
        /// Whether both are used, or the first only.
        both: bool,
        /// Samples a line.
        w: usize,
        /// `log2WD`.
        log2: u32,
        /// Each prediction's weight and offset.
        weights: [(i32, i32); 2],
    },
    /// Adds a residual to a block of 4, 8, 16 or 32 samples a side, as many as it has numbers
    /// for.
    Residual(&'a [i16]),
    /// Writes lines of `w` samples from one prediction, or the mean of two.
    Plain {
        /// The predictions, as long as each other.
        from: [&'a [i16]; 2],
        /// Whether both are used, or the first only.
        both: bool,
        /// Samples a line.
        w: usize,
    },
    /// Adds edge offsets to the first of three lines, given its neighbours.
    EdgeOffset {
        /// The line and its neighbours, as long as each other.
        lines: [&'a [u16]; 3],
        /// The offsets of a valley, the two corners and a peak.
        offsets: [i16; 4],
    },
    /// Adds edge or band offsets to whole lines of samples, written from a cache line on if
    /// `aligned`.
    LineOffsets {
        /// The samples, and as many again are written.
        from: &'a [u16],
        /// How far apart the lines are, and how long.
        stride: usize,
        /// `SaoEoClass`, 0 to 3, for edge offsets.
        class: usize,
        /// The first band with an offset, for band offsets.
        band: Option<u8>,
        /// The offsets of a valley, the two corners and a peak, or of the four bands.
        offsets: [i16; 4],
        /// Whether the first line written starts with a line of the processor's caches.
        aligned: bool,
    },
    /// Adds band offsets to a line.
    BandOffset {
        /// The line.
        line: &'a [u16],
        /// The first band with an offset.
        position: u8,
        /// The offsets of the four bands from there on.
        offsets: [i16; 4],
    },
    /// Copies a line.
    Copy(&'a [u16]),
}

/// Runs `step` on `data`, or if `bytes` on its numbers as bytes, and gives what is left there.
pub fn step(vector: bool, bytes: bool, step: Step<'_>, data: &[u16]) -> Vec<u16> {
    if bytes {
        let mut data: Vec<u8> = narrow(data);
        step_on(vector, 8, step, &mut data);
        data.into_iter().map(u16::from).collect()
    } else {
        let mut data = data.to_vec();
        step_on(vector, 10, step, &mut data);
        data
    }
}

/// The edge between two lines, or if not `down` between two columns.
fn across(down: bool) -> Edge {
    if down {
        Edge::Horizontal
    } else {
        Edge::Vertical
    }
}

/// `line` as samples of type `S`.
fn narrow<S: Sample>(line: &[u16]) -> Vec<S> {
    line.iter().map(|&v| S::new(i32::from(v))).collect()
}

fn step_on<S: Sample>(vector: bool, depth: u32, step: Step<'_>, data: &mut [S]) {
    let most = (1 << depth) - 1;
    match step {
        Step::LumaEdge {
            at: [at, stride],
            down,
            beta,
            tc,
            keep,
        } => {
            let edge = across(down);
            let (to, rules) = (
                Place { at, stride, edge },
                Rules {
                    beta,
                    tc,
                    keep,
                    most,
                },
            );
            if vector {
                simd::luma_edge(data, to, &rules);
            } else {
                edge::luma(data, to, &rules);
            }
        }
        Step::ChromaEdge {
            at: [at, stride],
            down,
            tc,
            keep,
        } => {
            let edge = across(down);
            let to = Place { at, stride, edge };
            let run = if vector {
                simd::chroma_edge
            } else {
                edge::chroma
            };
            run(data, to, tc, keep, most);
        }
        Step::Angular {
            refs,
            angle,
            swapped,
        } => match data.len() {
            0..64 => angular::<S, 4>(vector, refs, angle, swapped, data),
            64..256 => angular::<S, 8>(vector, refs, angle, swapped, data),
            256..1024 => angular::<S, 16>(vector, refs, angle, swapped, data),
            _ => angular::<S, 32>(vector, refs, angle, swapped, data),
        },
        Step::Weighted {
            from,
            both,
            w,
            log2,
            weights: lists,
        } => {
            let e = Some(Explicit { log2, lists });
            predicted(vector, depth, from, (both, w), e, data);
        }
        Step::Residual(residual) => added(vector, depth, residual, data),
        Step::Plain { from, both, w } => predicted(vector, depth, from, (both, w), None, data),
        Step::EdgeOffset { .. } | Step::LineOffsets { .. } | Step::BandOffset { .. } => {
            offset(vector, depth, step, data);
        }
        Step::Copy(line) => {
            let line = narrow::<S>(line);
            if vector {
                simd::copy(&line, data);
            } else {
                data.iter_mut().zip(line).for_each(|(to, v)| *to = v);
            }
        }
    }
}

/// [`Step::Residual`].
fn added<S: Sample>(vector: bool, depth: u32, residual: &[i16], data: &mut [S]) {
    let n = residual.len().isqrt();
    let to = Target {
        data,
        at: 0,
        stride: n,
    };
    let run = if vector {
        simd::add_block
    } else {
        transform::add_block
    };
    run(to, residual, n, depth);
}

/// [`Step::Weighted`], or [`Step::Plain`] without weights.
fn predicted<S: Sample>(
    vector: bool,
    depth: u32,
    [p, q]: [&[i16]; 2],
    (both, w): (bool, usize),
    weights: Option<Explicit>,
    data: &mut [S],
) {
    let to = Target {
        data,
        at: 0,
        stride: w,
    };
    match (weights, both, vector) {
        (Some(e), true, true) => simd::put_weighted_mean(to, p, q, w, depth, e),
        (Some(e), true, _) => put::weighted_mean(to, p, q, w, depth, e),
        (Some(e), _, true) => simd::put_weighted(to, p, w, depth, e.log2, e.lists[0]),
        (Some(e), ..) => put::weighted(to, p, w, depth, e.log2, e.lists[0]),
        (None, true, true) => simd::put_mean(to, p, q, w, depth),
        (None, true, _) => put::mean(to, p, q, w, depth),
        (None, _, true) => simd::put_one(to, p, w, depth),
        (None, ..) => put::one(to, p, w, depth),
    }
}

fn angular<S: Sample, const N: usize>(
    vector: bool,
    refs: &[u16; 97],
    angle: i32,
    swapped: bool,
    data: &mut [S],
) {
    let run = if vector {
        simd::angular::<S, N>
    } else {
        intra::angular::<S, N>
    };
    let to = Target {
        data,
        at: 0,
        stride: N,
    };
    run(refs, angle, swapped, to);
}

/// Writes finished samples as a frame has them: `u` shifted up by `up`, or with `v` as well the
/// two in turns; or if `bytes`, the two as bytes in turns.
pub fn finish(vector: bool, bytes: bool, u: &[u16], v: Option<&[u16]>, up: u32, to: &mut [u8]) {
    match (v, bytes) {
        (Some(v), true) => {
            let run = if vector { simd::pairs } else { output::pairs };
            run(&narrow::<u8>(u), &narrow::<u8>(v), 0, to);
        }
        (Some(v), _) => {
            let run = if vector { simd::pairs } else { output::pairs };
            run(u, v, up, to);
        }
        _ => {
            let run = if vector { simd::raised } else { output::raised };
            run(u, up, to);
        }
    }
}

/// The steps of [`step_on`] that add sample offsets.
fn offset<S: Sample>(vector: bool, depth: u32, step: Step<'_>, data: &mut [S]) {
    let most = (1i16 << depth) - 1;
    match step {
        Step::EdgeOffset { lines, offsets } => {
            let [s, a, b] = lines.map(narrow::<S>);
            let run = if vector {
                simd::edge_line
            } else {
                sao::edge_line
            };
            run([&s, &a, &b], data, offsets, most);
        }
        Step::LineOffsets {
            from,
            stride,
            class,
            band,
            offsets,
            aligned,
        } => {
            let from = narrow::<S>(from);
            let mut out = vec![S::default(); from.len() + 64];
            let to = if aligned {
                out.as_ptr().align_offset(64).min(64)
            } else {
                1
            };
            // The first line and the last may have no neighbours to compare with.
            let area = sao::Area {
                at: 0,
                to,
                stride,
                w: stride,
                lines: from.len() / stride.max(1),
            };
            let sides = sao::NEIGHBOURS.get(class).copied().unwrap_or_default();
            let away = sides.map(|[dx, dy]| dy as isize * stride as isize + dx as isize);
            match (band, vector) {
                (None, true) => simd::edge_lines(&from, &mut out, area, away, offsets, most),
                (None, false) => sao::edge_lines(&from, &mut out, area, away, offsets, most),
                (Some(band), true) => {
                    simd::band_lines(&from, &mut out, area, band, offsets, depth);
                }
                (Some(band), false) => {
                    sao::band_lines(&from, &mut out, area, band, offsets, depth);
                }
            }
            data.iter_mut()
                .zip(out.iter().skip(to))
                .for_each(|(d, &o)| *d = o);
        }
        Step::BandOffset {
            line,
            position,
            offsets,
        } => {
            let run = if vector {
                simd::band_line
            } else {
                sao::band_line
            };
            run(&narrow::<S>(line), data, position, offsets, depth);
        }
        _ => {}
    }
}
