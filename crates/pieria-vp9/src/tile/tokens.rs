//! A block's residual (6.4.21): each transform block's coefficients read (6.4.24 to 6.4.26)
//! onto the tape, with the contexts that says which blocks had some.

use super::{BLOCK_8X8, Tile};
use crate::boolean::Bits;
use crate::tables::coefs::PARETO_TABLE;
use crate::tables::scans as s;
use crate::tables::sizes as t;
use crate::util::{at, bump_at, idx, put, row};

/// `DCT_DCT`, `ADST_DCT` and `DCT_ADST`.
pub(crate) const DCT_DCT: u8 = 0;
pub(crate) const ADST_DCT: u8 = 1;
pub(crate) const DCT_ADST: u8 = 2;

/// `get_scan( plane, txSz, blockIdx )` (6.4.25) once `TxType` is known.
pub(crate) fn scan_of(tx: usize, tx_type: u8) -> &'static [u16] {
    match (tx, tx_type) {
        (0, ADST_DCT) => &s::ROW_SCAN_4X4,
        (0, DCT_ADST) => &s::COL_SCAN_4X4,
        (0, _) => &s::DEFAULT_SCAN_4X4,
        (1, ADST_DCT) => &s::ROW_SCAN_8X8,
        (1, DCT_ADST) => &s::COL_SCAN_8X8,
        (1, _) => &s::DEFAULT_SCAN_8X8,
        (2, ADST_DCT) => &s::ROW_SCAN_16X16,
        (2, DCT_ADST) => &s::COL_SCAN_16X16,
        (2, _) => &s::DEFAULT_SCAN_16X16,
        _ => &s::DEFAULT_SCAN_32X32,
    }
}

/// What reading a coefficient takes of its place in the scan, worked out once for each scan:
/// eight bytes, so that one place is found where the last one was, not five.
#[derive(Debug, Clone, Copy)]
struct Place {
    /// Its place in the transform block.
    pos: u16,
    /// The places of the two coefficients whose classes give its context (9.3.2), as
    /// [`neighbours`] finds them.
    beside: [u16; 2],
    /// Its band's row in a table of the six contexts of each band.
    band: u16,
}

/// The places of `scan`, of a transform block `1 << shift` wide, whose bands are `bands`.
#[expect(
    clippy::indexing_slicing,
    reason = "a const fn can't use get; `c` stays below `N`, the size of both tables, and one \
              past it would stop the build, not a decoder"
)]
const fn places<const N: usize>(
    scan: &[u16; N],
    shift: usize,
    tx_type: u8,
    bands: &[u8],
) -> [Place; N] {
    let none = Place {
        pos: 0,
        beside: [0; 2],
        band: 0,
    };
    let mut out = [none; N];
    let mut c = 0;
    while c < N {
        let [a, b] = if c > 0 {
            neighbours(scan[c] as usize, shift, tx_type)
        } else {
            [0, 0]
        };
        out[c] = Place {
            pos: scan[c],
            beside: [a as u16, b as u16],
            band: bands[c] as u16 * 6,
        };
        c += 1;
    }
    out
}

const BANDS: &[u8] = &t::COEFBAND_8X8PLUS;
static PLACES_4X4: [[Place; 16]; 3] = [
    places(&s::DEFAULT_SCAN_4X4, 2, DCT_DCT, &t::COEFBAND_4X4),
    places(&s::ROW_SCAN_4X4, 2, ADST_DCT, &t::COEFBAND_4X4),
    places(&s::COL_SCAN_4X4, 2, DCT_ADST, &t::COEFBAND_4X4),
];
static PLACES_8X8: [[Place; 64]; 3] = [
    places(&s::DEFAULT_SCAN_8X8, 3, DCT_DCT, BANDS),
    places(&s::ROW_SCAN_8X8, 3, ADST_DCT, BANDS),
    places(&s::COL_SCAN_8X8, 3, DCT_ADST, BANDS),
];
static PLACES_16X16: [[Place; 256]; 3] = [
    places(&s::DEFAULT_SCAN_16X16, 4, DCT_DCT, BANDS),
    places(&s::ROW_SCAN_16X16, 4, ADST_DCT, BANDS),
    places(&s::COL_SCAN_16X16, 4, DCT_ADST, BANDS),
];
static PLACES_32X32: [Place; 1024] = places(&s::DEFAULT_SCAN_32X32, 5, DCT_DCT, BANDS);

/// The places of the scan of [`scan_of`].
fn places_of(tx: usize, tx_type: u8) -> &'static [Place] {
    let kind = match tx_type {
        ADST_DCT => 1,
        DCT_ADST => 2,
        _ => 0,
    };
    let of = match tx {
        0 => PLACES_4X4.get(kind).map(<[_; _]>::as_slice),
        1 => PLACES_8X8.get(kind).map(<[_; _]>::as_slice),
        2 => PLACES_16X16.get(kind).map(<[_; _]>::as_slice),
        _ => Some(PLACES_32X32.as_slice()),
    };
    of.unwrap_or_default()
}

/// `TxType` (6.4.25) of a transform block of size `tx` in `plane`: `mode` is the intra mode
/// it is predicted with, 10 or more for an inter block.
pub(crate) fn tx_type_of(plane: usize, tx: usize, lossless: bool, mode: u8) -> u8 {
    if plane > 0 || tx == 3 || (tx == 0 && lossless) {
        DCT_DCT
    } else {
        at(&t::MODE2TXFM_MAP, usize::from(mode))
    }
}

/// `get_uv_tx_size( )` (6.4.22) for a block of `size` and `tx_size`.
pub(crate) fn uv_tx_size(size: usize, tx_size: u8, sub: [usize; 2]) -> u8 {
    if size < BLOCK_8X8 {
        return 0;
    }
    let plane = idx(row(row(&t::SS_SIZE_LOOKUP, size), sub[0]), sub[1]);
    tx_size.min(at(&t::MAX_TXSIZE_LOOKUP, plane))
}

/// The size of a block of `size` in 4x4 blocks of `plane`: `num4x4w` and `num4x4h` of
/// 6.4.21.
pub(crate) fn plane_4x4(size: usize, plane: usize, sub: [usize; 2]) -> [usize; 2] {
    let size = size.max(BLOCK_8X8);
    let size = if plane > 0 {
        idx(row(row(&t::SS_SIZE_LOOKUP, size), sub[0]), sub[1])
    } else {
        size
    };
    [
        idx(&t::NUM_4X4_BLOCKS_WIDE_LOOKUP, size),
        idx(&t::NUM_4X4_BLOCKS_HIGH_LOOKUP, size),
    ]
}

/// `pareto( node, prob )` (9.3.2) for the nodes from 2, by `prob`: entry `node - 2`.
static PARETO: [[u8; 8]; 256] = pareto();

#[expect(
    clippy::indexing_slicing,
    reason = "a const fn can't use get; `x + 1` is within the table for every even `prob` below \
              256, and one past it would stop the build, not a decoder"
)]
const fn pareto() -> [[u8; 8]; 256] {
    let mut out = [[0; 8]; 256];
    let mut prob = 1;
    while prob < 256 {
        let x = (prob - 1) / 2;
        let mut i = 0;
        while i < 8 {
            let low = PARETO_TABLE[x][i];
            out[prob][i] = if prob % 2 == 1 {
                low
            } else {
                ((low as u16 + PARETO_TABLE[x + 1][i] as u16) >> 1) as u8
            };
            i += 1;
        }
        prob += 1;
    }
    out
}

/// The transform blocks of a plane of a block.
#[derive(Debug, Clone, Copy)]
struct Blocks {
    plane: usize,
    /// Its width and height, and how much of each is in the frame, in 4x4 blocks.
    size: [usize; 2],
    held: [usize; 2],
    /// Where its contexts start, above it and to its left.
    start: [usize; 2],
    /// `txSz`.
    tx: usize,
}

/// Sets the `n` entries of `contexts` from `from` to 0.
#[inline(always)]
fn clear(contexts: &mut [u8], from: usize, n: usize) {
    let of = contexts.get_mut(from..from + n);
    of.unwrap_or_default().iter_mut().for_each(|c| *c = 0);
}

/// Whether any of the `N` entries of `contexts` from `from` isn't 0.
#[inline(always)]
fn any<const N: usize>(contexts: &[u8], from: usize) -> bool {
    let of = contexts.get(from..).and_then(|of| of.first_chunk::<N>());
    of.is_some_and(|of| *of != [0; N])
}

/// Sets the `N` entries of `contexts` from `from` to `value`, those past the first `held` to 0:
/// no block of the frame lies there.
#[inline(always)]
fn mark<const N: usize>(contexts: &mut [u8], from: usize, value: u8, held: usize) {
    let of = contexts.get_mut(from..);
    let Some(of) = of.and_then(|of| of.first_chunk_mut::<N>()) else {
        return;
    };
    *of = [value; N];
    if held < N {
        of.iter_mut().skip(held).for_each(|c| *c = 0);
    }
}

impl<D: Bits> Tile<'_, D> {
    /// `residual( )` (6.4.21), but for the prediction and reconstruction, which come once the
    /// frame's symbols are read.
    pub(super) fn residual(&mut self) {
        let f = self.f;
        let sub = [f.sub_x, f.sub_y];
        let mi = self.b.mi;
        let uv_tx = uv_tx_size(self.b.size, mi.tx_size, sub);
        for plane in 0..3 {
            let [w4, h4] = plane_4x4(self.b.size, plane, sub);
            let [sx, sy] = if plane > 0 { sub } else { [0, 0] };
            let (base_x, base_y) = ((self.b.col * 2) >> sx, (self.b.row * 2) >> sy);
            // Where the block's contexts start.
            let start = [
                base_x - ((self.cells.start * 2) >> sx),
                base_y & ((16 >> sy) - 1),
            ];
            if mi.skip {
                let [above, left] = self.nonzero(plane);
                clear(above, start[0], w4);
                clear(left, start[1], h4);
                continue;
            }
            // How many of the block's 4x4 blocks across and down are in the frame.
            let held = [
                ((f.mi_cols * 2) >> sx).saturating_sub(base_x),
                ((f.mi_rows * 2) >> sy).saturating_sub(base_y),
            ];
            let tx = usize::from(if plane > 0 { uv_tx } else { mi.tx_size });
            let whole = Blocks {
                plane,
                size: [w4, h4],
                held,
                start,
                tx,
            };
            match tx {
                0 => self.blocks::<1>(whole),
                1 => self.blocks::<2>(whole),
                2 => self.blocks::<4>(whole),
                _ => self.blocks::<8>(whole),
            }
        }
    }

    /// `AboveNonzeroContext` and `LeftNonzeroContext` of `plane`.
    #[inline(always)]
    fn nonzero(&mut self, plane: usize) -> [&mut [u8]; 2] {
        let above = self.above.nonzero.get_mut(plane);
        let left = self.left.nonzero.get_mut(plane);
        [
            above.map_or(&mut [], Vec::as_mut_slice),
            left.map_or(&mut [], |left| left.as_mut_slice()),
        ]
    }

    /// The residual of a plane of a block, its transform blocks `STEP` 4x4 blocks wide.
    fn blocks<const STEP: usize>(&mut self, b: Blocks) {
        let mi = self.b.mi;
        let [w4, h4] = b.size;
        let mut block_idx = 0;
        for y in (0..h4).step_by(STEP) {
            for x in (0..w4).step_by(STEP) {
                let mode = if self.b.size < BLOCK_8X8 {
                    at(&mi.sub_modes, block_idx)
                } else {
                    mi.y_mode
                };
                block_idx += 1;
                let (above_at, left_at) = (b.start[0] + x, b.start[1] + y);
                let [above, left] = self.nonzero(b.plane);
                if x >= b.held[0] || y >= b.held[1] {
                    clear(above, above_at, STEP);
                    clear(left, left_at, STEP);
                    continue;
                }
                // The context of the block's first coefficient (9.3.2): whether the blocks above
                // it and to its left had coefficients. What lies past the frame's edge
                // is held as 0, so it says nothing here.
                let ctx = usize::from(any::<STEP>(above, above_at))
                    + usize::from(any::<STEP>(left, left_at));
                let mode = if mi.is_inter() { 10 } else { mode };
                let tx_type = tx_type_of(b.plane, b.tx, self.f.lossless, mode);
                let nonzero = u8::from(self.tokens([b.plane, b.tx], tx_type, ctx));
                let [above, left] = self.nonzero(b.plane);
                mark::<STEP>(above, above_at, nonzero, b.held[0] - x);
                mark::<STEP>(left, left_at, nonzero, b.held[1] - y);
            }
        }
    }

    /// `tokens( plane, startX, startY, txSz, blockIdx )` (6.4.24) for a block of size `tx` in
    /// `plane`, of `tx_type`, whose first coefficient has the context `ctx`: whether any
    /// coefficient was read.
    fn tokens(&mut self, [plane, tx]: [usize; 2], tx_type: u8, ctx: usize) -> bool {
        // Compiled apart, so that the loop holds no more than it needs.
        if self.f.counting {
            self.tokens_as::<true>([plane, tx], tx_type, ctx)
        } else {
            self.tokens_as::<false>([plane, tx], tx_type, ctx)
        }
    }

    /// [`Tile::tokens`], the symbols counted if `COUNTING`.
    fn tokens_as<const COUNTING: bool>(
        &mut self,
        [plane, tx]: [usize; 2],
        tx_type: u8,
        mut ctx: usize,
    ) -> bool {
        let (plane_type, inter) = (usize::from(plane > 0), usize::from(self.b.mi.is_inter()));
        let probs = row(row(row(&self.f.probs.coef, tx), plane_type), inter).as_flattened();
        let depth = self.f.bit_depth;
        let at3 = [tx, plane_type, inter];
        let (Some(more_counts), Some(token_counts)) = (
            in3(&mut self.counts.more_coefs, at3),
            in3(&mut self.counts.token, at3),
        ) else {
            return false;
        };
        let (more_counts, token_counts) = (
            more_counts.as_flattened_mut(),
            token_counts.as_flattened_mut(),
        );
        let places = places_of(tx, tx_type);
        // The decoder's state beside the loop, so that it stays in registers through it.
        let mut d = self.d.clone();
        let read = &mut *self.cache.1;
        let classes = &mut *self.cache.0;
        let mut c = 0;
        let mut next = places.first();
        'block: while let Some(&(mut place)) = next {
            // Whether there are more coefficients is asked before the first, and after
            // each that isn't 0.
            let mut from = usize::from(place.band) + ctx;
            let mut p = at(probs, from);
            let more = d.read(p[0]);
            if COUNTING {
                bump_at(more_counts, from, usize::from(more));
            }
            if !more {
                break;
            }
            // The run of zeros before the next coefficient that isn't.
            while !d.read(p[1]) {
                if COUNTING {
                    bump_at(token_counts, from, 0);
                }
                put(classes, usize::from(place.pos), 0);
                put(read, c, 0);
                c += 1;
                let Some(&after) = places.get(c) else {
                    break 'block;
                };
                place = after;
                ctx = context(classes, place.beside);
                from = usize::from(place.band) + ctx;
                p = at(probs, from);
            }
            let (value, class) = token(&mut d, p, depth);
            if COUNTING {
                bump_at(token_counts, from, usize::from(class.min(2)));
            }
            put(
                classes,
                usize::from(place.pos),
                at(&t::ENERGY_CLASS, usize::from(class)),
            );
            put(read, c, value);
            c += 1;
            next = places.get(c);
            if let Some(place) = next {
                ctx = context(classes, place.beside);
            }
        }
        self.d = d;
        self.tape
            .coefs
            .extend_from_slice(read.get(..c).unwrap_or_default());
        self.tape.eobs.push(c as u16);
        self.b.eob_total += c as u32;
        c > 0
    }
}

/// A `token` that isn't `ZERO_TOKEN`, whose first bit is read, and what follows it (6.4.24,
/// 6.4.26): the coefficient with its sign, and the token.
#[inline(always)]
fn token(d: &mut impl Bits, p: [u8; 3], depth: u32) -> (i32, u8) {
    let (coef, token) = if !d.read(p[2]) {
        (1, 1)
    } else {
        let more = row(&PARETO, usize::from(p[2]));
        if !d.read(more[0]) {
            if !d.read(more[1]) {
                (2, 2)
            } else if !d.read(more[2]) {
                (3, 3)
            } else {
                (4, 4)
            }
        } else {
            category(d, more, depth)
        }
    };
    (if d.read(128) { -coef } else { coef }, token)
}

/// A `token` from `DCT_VAL_CAT1` on, and the coefficient its bits add up to.
#[inline(always)]
fn category(d: &mut impl Bits, p: &[u8; 8], depth: u32) -> (i32, u8) {
    let token = if !d.read(p[3]) {
        5 + u8::from(d.read(p[4]))
    } else if !d.read(p[5]) {
        7 + u8::from(d.read(p[6]))
    } else {
        9 + u8::from(d.read(p[7]))
    };
    let [cat, extra, base] = *row(&t::EXTRA_BITS, usize::from(token));
    let mut coef = i32::from(base);
    if token == 10 {
        for e in 0..depth - 8 {
            coef += i32::from(d.read(255)) << (5 + depth - e);
        }
    }
    let probs = row(&t::CAT_PROBS, usize::from(cat));
    for (e, &prob) in probs.iter().take(usize::from(extra)).enumerate() {
        coef += i32::from(d.read(prob)) << (usize::from(extra) - 1 - e);
    }
    (coef, token)
}

/// The table at `at` of `tables`.
fn in3<T, const A: usize, const B: usize, const C: usize>(
    tables: &mut [[[T; A]; B]; C],
    at: [usize; 3],
) -> Option<&mut T> {
    tables.get_mut(at[0])?.get_mut(at[1])?.get_mut(at[2])
}

/// `TokenCache`: the size class of each coefficient read of the transform block; and the
/// coefficients read of it, before they go on the tape.
#[derive(Debug, Clone)]
pub(crate) struct TokenCache(Box<[u8; 1024]>, Box<[i32; 1024]>);

impl Default for TokenCache {
    fn default() -> Self {
        Self(Box::new([0; 1024]), Box::new([0; 1024]))
    }
}

/// The places of the two coefficients whose classes give the context of the coefficient
/// at `pos` of a transform block `1 << shift` wide (9.3.2): above it and to its left, or
/// one of the two twice at the block's edges and for the scans that go by rows or columns.
const fn neighbours(pos: usize, shift: usize, tx_type: u8) -> [usize; 2] {
    let (i, j) = (pos >> shift, pos & ((1 << shift) - 1));
    let above = pos.wrapping_sub(1 << shift);
    let left = pos.wrapping_sub(1);
    if i > 0 && j > 0 {
        match tx_type {
            DCT_ADST => [above, above],
            ADST_DCT => [left, left],
            _ => [above, left],
        }
    } else if i > 0 {
        [above, above]
    } else {
        [left, left]
    }
}

/// The context of a coefficient (9.3.2) from the classes of the two at `a` and `b`.
#[inline(always)]
fn context(classes: &[u8; 1024], [a, b]: [u16; 2]) -> usize {
    (1 + usize::from(at(classes, usize::from(a))) + usize::from(at(classes, usize::from(b)))) >> 1
}
