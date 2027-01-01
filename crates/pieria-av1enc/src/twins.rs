//! The vector code beside its scalar twins, for the `av1_simd` fuzz target to compare (see
//! `docs/decisions/simd.md`). Not part of the crate's interface.

use crate::simd;
use crate::transform;

/// The instruction sets the processor can run, the twins' first, by name.
pub fn levels() -> Vec<String> {
    simd::levels().iter().map(|l| format!("{l:?}")).collect()
}

/// `n` × `n` matrix products of `a` and `b` (by rows) with each instruction set of
/// [`levels`], then with the twin, each output as its bits.
pub fn matmul(a: &[f64], b: &[f64], n: usize) -> (Vec<Vec<u64>>, Vec<u64>) {
    let bits = |v: Vec<f64>| v.iter().map(|f| f.to_bits()).collect::<Vec<_>>();
    let each = simd::levels()
        .into_iter()
        .map(|at| {
            let mut out = vec![0.0; n * n];
            simd::matmul_at(at, a, b, n, &mut out);
            bits(out)
        })
        .collect();
    let mut twin = vec![0.0; n * n];
    simd::matmul_twin(a, b, n, &mut twin);
    (each, bits(twin))
}

/// The filters' two passes on samples of 16 bits: `h` rows of `w` outputs from `samples`,
/// `stride` to a row, along the rows with the first of `taps` and down the columns with the
/// second, clipped to `max`, no sample over which `samples` may hold, and the second pass as a
/// part of a prediction from two frames; with each instruction set and then with the twins,
/// the passes' outputs one after the other.
pub fn taps(
    samples: &[u16],
    stride: usize,
    (w, h): (usize, usize),
    taps: &[[i16; 8]; 2],
    max: u16,
) -> (Vec<Vec<i32>>, Vec<i32>) {
    let (rows, [across, along]) = (h + 7, taps);
    type Pass<'a, T> = &'a dyn Fn(&[i16], &mut [T]);
    let run = |rows_pass: &dyn Fn(&mut [i16]), cols_pass: Pass<'_, u16>, part: Pass<'_, i16>| {
        let (mut first, mut second, mut third) =
            (vec![0; w * rows], vec![0; w * h], vec![0; w * h]);
        rows_pass(&mut first);
        cols_pass(&first, &mut second);
        // Halved, what the first pass makes keeps the part's results in its 16 bits.
        let half: Vec<i16> = first.iter().map(|&v| v >> 1).collect();
        part(&half, &mut third);
        let passes = first.into_iter().map(i32::from);
        let passes = passes.chain(second.into_iter().map(i32::from));
        passes.chain(third.into_iter().map(i32::from)).collect()
    };
    let from = (samples, stride);
    let each = simd::levels()
        .into_iter()
        .map(|at| {
            run(
                &|o| simd::taps::along(at, from, (w, rows), across, max < 256, o),
                &|i, o| simd::taps::down(at, i, (w, h), along, max, o),
                &|i, o| simd::taps::part(at, i, (w, h), along, o),
            )
        })
        .collect();
    let twin = run(
        &|o| simd::taps::along_twin(from, (w, rows), across, o),
        &|i, o| simd::taps::down_twin(i, (w, h), along, max, o),
        &|i, o| simd::taps::part_twin(i, (w, h), along, o),
    );
    (each, twin)
}

/// [`taps`] for samples held in bytes, clipped to 255.
pub fn taps_bytes(
    samples: &[u8],
    stride: usize,
    (w, h): (usize, usize),
    taps: &[[i16; 8]; 2],
) -> (Vec<Vec<i32>>, Vec<i32>) {
    use simd::taps::bytes;
    let (rows, [across, along]) = (h + 7, taps);
    let run = |rows_pass: &dyn Fn(&mut [i16]), cols_pass: &dyn Fn(&[i16], &mut [u8])| {
        let (mut first, mut second) = (vec![0; w * rows], vec![0; w * h]);
        rows_pass(&mut first);
        cols_pass(&first, &mut second);
        let first = first.into_iter().map(i32::from);
        first.chain(second.into_iter().map(i32::from)).collect()
    };
    let from = (samples, stride);
    let at_level = |at| {
        run(
            &|o| bytes::along(at, from, (w, rows), across, o),
            &|i, o| bytes::down(at, i, (w, h), along, o),
        )
    };
    // Each level, and the best one again without the wider instructions it may reach.
    let mut each: Vec<Vec<i32>> = simd::levels().into_iter().map(at_level).collect();
    each.push(simd::narrowly(|| at_level(simd::level())));
    let twin = run(
        &|o| bytes::along_twin(from, (w, rows), across, o),
        &|i, o| bytes::down_twin(i, (w, h), along, o),
    );
    (each, twin)
}

/// The levels of `coefficients` at a step of `step`, with 0.42 of a step added before they are
/// rounded down, `most` the largest, and those of ±1 dropped that don't save a squared error
/// of `worth`: with each instruction set, then with the twin.
pub fn levels_of(
    coefficients: &[f64],
    step: f64,
    most: i32,
    worth: f64,
) -> (Vec<Vec<i32>>, Vec<i32>) {
    let rule = simd::quant::Rule {
        step,
        round: 0.42,
        most,
        gain: 0.125,
        worth,
    };
    let each = simd::levels()
        .into_iter()
        .map(|at| {
            let mut out = vec![0; coefficients.len()];
            simd::quant::levels(at, coefficients, &rule, &mut out);
            out
        })
        .collect();
    let mut twin = vec![0; coefficients.len()];
    simd::quant::levels_twin(coefficients, &rule, &mut twin);
    (each, twin)
}

/// The levels of the block `source` predicted as `pred`, `4 << tx` wide (`tx` 0 to 3), at
/// `bit_depth` and quantizer index `qindex`, straight from the samples: with the steps
/// compiled for the widest registers the processor has, then with the plain ones. Each is
/// the levels by rows, then the block's end and the rows written.
pub fn quick_levels(
    source: &[u16],
    pred: &[u16],
    tx: usize,
    (bit_depth, qindex): (u8, u8),
) -> (Vec<i32>, Vec<i32>) {
    use crate::forward::{Forward, Room, Steps};
    let forward = Forward::quick();
    let n = 4usize << tx.min(3);
    let Some(quick) = forward.quicker() else {
        return (Vec::new(), Vec::new());
    };
    let quantizer = crate::quant::Quantizer::new(bit_depth, qindex.max(1));
    let steps = Steps::new(|tx| quantizer.rules(tx, 30.0));
    let block = (source, pred);
    let run = |wide: bool| {
        let (mut levels, mut room) = (vec![0; n * n], Room::default());
        let made = match wide {
            true => quick.levels_of(&block, tx.min(3), &steps, &mut levels, &mut room),
            false => quick.levels_plainly(&block, tx.min(3), &steps, &mut levels, &mut room),
        };
        levels.extend([made.end as i32, made.rows as i32]);
        levels
    };
    (run(true), run(false))
}

/// The inverse DCT of the levels `turned` (the level of row `k`, column `x` at
/// `x * held + k`, for the first `held` rows of a block `4 << tx` wide, `tx` 1 to 3) added
/// to `pred`, samples of 8 bits or of 10 as `ten` says, at quantizer index `qindex`: with
/// the passes compiled for the widest registers the processor has, then with the plain
/// ones. Each is the verdict and, where it is good, the samples.
pub fn fused_inverse(
    turned: &[i32],
    (tx, held): (usize, usize),
    pred: &[u16],
    (ten, qindex): (bool, u8),
) -> [(bool, Vec<u16>); 2] {
    use crate::lean::Sample;
    use crate::transform::lanes::fused::{Dequant, Turned, inverse_onto, inverse_plainly};
    fn run<T: Sample>(
        turned: &[i32],
        (tx, held): (usize, usize),
        pred: &[u16],
        qindex: u8,
    ) -> [(bool, Vec<u16>); 2] {
        let quantizer = crate::quant::Quantizer::new(T::DEPTH, qindex.max(1));
        let q = Dequant {
            dc: quantizer.dc(),
            ac: quantizer.ac(),
        };
        let levels = Turned {
            levels: turned,
            held,
        };
        let pred: Vec<T> = pred.iter().map(|&s| T::of(s)).collect();
        [true, false].map(|wide| {
            let mut recon = vec![T::default(); pred.len()];
            let ok = match wide {
                true => inverse_onto(levels, tx, q, &pred, &mut recon),
                false => inverse_plainly(levels, tx, q, &pred, &mut recon),
            };
            let samples = recon.iter().map(|&s| s.into());
            (ok, samples.filter(|_| ok).collect())
        })
    }
    match ten {
        true => run::<u16>(turned, (tx, held), pred, qindex),
        false => run::<u8>(turned, (tx, held), pred, qindex),
    }
}

/// The 2D inverse transform of `dequant` (a square `4 << tx` wide by rows, `tx` 0 to 3) of
/// type `kind` at `bit_depth`, several rows or columns at a time and then one at a time: for
/// each, whether every value stayed in range, and the residual.
pub fn inverse(
    dequant: &[i32],
    tx: usize,
    kind: u8,
    bit_depth: u8,
) -> ((bool, Vec<i32>), (bool, Vec<i32>)) {
    let n = (4usize << tx) * (4 << tx);
    let (mut wide, mut single) = (vec![0; n], vec![0; n]);
    let ok = transform::inverse_2d(dequant, tx, kind, bit_depth, &mut wide);
    let expected = transform::inverse_2d_single(dequant, tx, kind, bit_depth, &mut single);
    ((ok, wide), (expected, single))
}

/// Sums of absolute differences over a block of `n` × `n` samples of 16 bits in planes of
/// `stride` samples a row (`block` and `against`, each from the block's first sample on),
/// against `against` itself and against its means with the samples `after` on, stopping at
/// `stop`: with each instruction set (and again as bytes are summed, where every sample is
/// under 256), then with the twins. Each gives the two block sums and the first row's two
/// sums.
pub fn rows(
    block: &[u16],
    against: &[u16],
    (stride, n, after): (usize, usize, usize),
    stop: u64,
) -> (Vec<[u64; 4]>, [u64; 4]) {
    use simd::rows::{Pair, sad, sad_block, sad_block_twin, sad_mean, sad_mean_twin, sad_twin};
    let pair = |mean_with| Pair {
        block: (block, stride),
        against: (against, stride),
        mean_with,
        n,
    };
    let first = |s: &[u16]| s.get(..n.min(s.len())).unwrap_or(&[]).to_vec();
    let (b, a) = (first(block), first(against));
    let with = first(against.get(after.min(against.len())..).unwrap_or(&[]));
    let mut each: Vec<[u64; 4]> = simd::levels()
        .into_iter()
        .map(|at| {
            [
                sad_block(at, &pair(None), stop),
                sad_block(at, &pair(Some(after)), stop),
                u64::from(sad(at, &b, &a)),
                u64::from(sad_mean(at, &b, &a, &with)),
            ]
        })
        .collect();
    // The best level again without the wider instructions it may reach.
    each.push(simd::narrowly(|| {
        let at = simd::level();
        [
            sad_block(at, &pair(None), stop),
            sad_block(at, &pair(Some(after)), stop),
            u64::from(sad(at, &b, &a)),
            u64::from(sad_mean(at, &b, &a, &with)),
        ]
    }));
    // Samples all under 256 are also summed as those of a picture of 8 bits are.
    if block.iter().chain(against).all(|&s| s < 256) {
        each.extend(simd::levels().into_iter().map(|at| {
            [
                simd::rows::sad_block_narrow(at, &pair(None), stop),
                simd::rows::sad_block_narrow(at, &pair(Some(after)), stop),
                u64::from(sad(at, &b, &a)),
                u64::from(sad_mean(at, &b, &a, &with)),
            ]
        }));
    }
    let twin = [
        sad_block_twin(&pair(None), stop),
        sad_block_twin(&pair(Some(after)), stop),
        u64::from(sad_twin(&b, &a)),
        u64::from(sad_mean_twin(&b, &a, &with)),
    ];
    (each, twin)
}

/// Sums of absolute differences over a block of `n` × `n` bytes, rows `stride` apart
/// (`block` and `against`, each from the block's first byte on), against `against` itself
/// and against its means with the bytes `after` on, stopping at `stop`: with each
/// instruction set, then with the twin.
pub fn bytes(
    block: &[u8],
    against: &[u8],
    (stride, n, after): (usize, usize, usize),
    stop: u64,
) -> (Vec<[u64; 2]>, [u64; 2]) {
    use simd::bytes::{Pair, sad, sad_twin};
    let pair = |mean_with| Pair {
        block: (block, stride),
        against: (against, stride),
        mean_with,
        n,
    };
    let both = |sum: &dyn Fn(&Pair<'_>) -> u64| [sum(&pair(None)), sum(&pair(Some(after)))];
    let each = simd::levels().into_iter();
    #[cfg(target_arch = "x86_64")]
    let narrow = each
        .clone()
        .map(|at| both(&|p| simd::bytes::sad_narrow(at, p, stop)));
    let each = each.map(|at| both(&|p| sad(at, p, stop)));
    #[cfg(target_arch = "x86_64")]
    let each = each.chain(narrow);
    (each.collect(), both(&|p| sad_twin(p, stop)))
}

/// Sums of absolute differences over a block of `n` × `n` bytes, rows `stride` apart
/// (`block` and `against`, each from the block's first byte on): against `against`, against its
/// means with the bytes `after` on, and against the mean of the two; with each instruction
/// set that has code for it, then in plain Rust. None where a plane doesn't hold its rows.
pub fn three(
    block: &[u8],
    against: &[u8],
    (stride, n, after): (usize, usize, usize),
) -> Option<(Vec<[u64; 3]>, [u64; 3])> {
    use simd::three::{three, twin};
    let sides = [(against, stride, 0), (against, stride, after)];
    let sums = |at| three(at, (block, stride), sides, n);
    let wide: Vec<_> = simd::levels().into_iter().filter_map(sums).collect();
    let narrow = simd::levels().into_iter();
    let narrow = narrow.filter_map(|at| simd::narrowly(|| sums(at)));
    let each: Vec<_> = wide.into_iter().chain(narrow).collect();
    (!each.is_empty()).then(|| (each, twin((block, stride), sides, n)))
}

/// The CDEF filter over the block of `n` × `n` samples (4 or 8, of at most 10 bits) that
/// lies `own` after the first sample of `window`, a plane of `stride` samples a row, with
/// `taps` (a neighbour's place in the window, its weight, its strength and its shift, whose
/// weights add up to at most 24 and strengths are 1 to 60): with each instruction set, then
/// with the twin; none where the window doesn't hold the block and its neighbours.
#[allow(clippy::type_complexity, reason = "each level's block and the twin's")]
pub fn cdef(
    window: &[u16],
    (stride, own, n): (usize, usize, usize),
    taps: &[(usize, i16, i16, u32)],
) -> Option<(Vec<[[u16; 8]; 8]>, [[u16; 8]; 8])> {
    use simd::cdef::{Block, filter_block, filter_block_twin};
    let block = Block {
        window,
        stride,
        own,
        n,
    };
    let mut each = Vec::new();
    for at in simd::levels() {
        let mut out = [[0; 8]; 8];
        if !filter_block(at, &block, taps, &mut out) {
            return None;
        }
        each.push(out);
    }
    let mut twin = [[0; 8]; 8];
    filter_block_twin(&block, taps, &mut twin);
    Some((each, twin))
}

/// [`cdef`] for a block of 8 × 8 samples held in bytes, whose window `window` holds from
/// two rows above and two columns left of it, `stride` to a row: with each instruction set
/// and then with the twin; none if the window doesn't hold the rows the taps read.
pub fn cdef_bytes(
    window: &[u8],
    stride: usize,
    taps: &[(usize, i16, i16, u32)],
) -> Option<(Vec<Vec<u8>>, Vec<u8>)> {
    use simd::cdef::bytes;
    let block = bytes::Block {
        window,
        stride,
        own: 2 * stride + 2,
    };
    let mut each = Vec::new();
    // Each level, and the best one again without the wider instructions it may reach.
    let narrow = [(simd::level(), true)];
    let wide = simd::levels().into_iter().map(|at| (at, false));
    for (at, held) in wide.chain(narrow) {
        let mut out = [[0u8; 8]; 8];
        let filtered = match held {
            true => simd::narrowly(|| bytes::filter_block(at, &block, taps, &mut out)),
            false => bytes::filter_block(at, &block, taps, &mut out),
        };
        if !filtered {
            return None;
        }
        each.push(out.as_flattened().to_vec());
    }
    let mut twin = [[0u8; 8]; 8];
    bytes::filter_block_twin(&block, taps, &mut twin);
    Some((each, twin.as_flattened().to_vec()))
}

/// [`cdef`] for a block at a frame's edge: `window` with each sample `gone` marks, counted
/// from the window's first and outside the block, standing for a neighbour outside the
/// frame, which the filter leaves out.
#[allow(clippy::type_complexity, reason = "each level's block and the twin's")]
pub fn cdef_edged(
    window: &[u16],
    (stride, own, n): (usize, usize, usize),
    taps: &[(usize, i16, i16, u32)],
    gone: &[usize],
) -> Option<(Vec<[[u16; 8]; 8]>, [[u16; 8]; 8])> {
    use simd::cdef::{Block, GONE, filter_block_edged, filter_block_edged_twin};
    let mut window = window.to_vec();
    let inside = |at: usize| {
        let (y, x) = (
            at.checked_sub(own)? / stride.max(1),
            at.checked_sub(own)? % stride.max(1),
        );
        Some(y < n && x < n)
    };
    for &at in gone {
        if let (Some(false) | None, Some(s)) = (inside(at), window.get_mut(at)) {
            *s = GONE;
        }
    }
    let block = Block {
        window: &window,
        stride,
        own,
        n,
    };
    let mut each = Vec::new();
    for at in simd::levels() {
        let mut out = [[0; 8]; 8];
        if !filter_block_edged(at, &block, taps, &mut out) {
            return None;
        }
        each.push(out);
    }
    let mut twin = [[0; 8]; 8];
    filter_block_edged_twin(&block, taps, &mut twin);
    Some((each, twin))
}

/// The deblocking filter across the eight lines of an edge, vertical or not, filtered at
/// `size` (4, 8 or 16) in a luma or chroma plane, at a level of 0 to 63 and a sharpness of 0
/// to 7, on samples of `depth` bits (8 or 10): `block` holds the lines as
/// `simd::deblock::Eight` lays them out, a row every `stride`. With each instruction set,
/// then with the twin; none where the block doesn't hold the lines.
#[allow(clippy::type_complexity, reason = "each level's block and the twin's")]
pub fn deblock(
    block: &[u16],
    stride: usize,
    (vertical, size, chroma): (bool, usize, bool),
    (level, sharpness): (u8, u8),
    depth: u8,
) -> Option<(Vec<Vec<u16>>, Vec<u16>)> {
    use crate::deblock::Strength;
    use simd::deblock::{Eight, filter, filter_twin};
    let st = Strength::new(level.min(63), sharpness.min(7));
    let eight = |block: &mut Vec<u16>, at: Option<simd::Level>| {
        let mut e = Eight {
            block,
            stride,
            vertical,
            size,
            chroma,
        };
        match at {
            Some(at) => filter(at, &mut e, st, depth),
            None => filter_twin(&mut e, st, depth),
        }
    };
    let mut each = Vec::new();
    for at in simd::levels() {
        let mut own = block.to_vec();
        if !eight(&mut own, Some(at)) {
            return None;
        }
        each.push(own);
    }
    let mut twin = block.to_vec();
    eight(&mut twin, None).then_some((each, twin))
}
