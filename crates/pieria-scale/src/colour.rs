//! Pictures whose colours change on the way: every output sample is made of all three of the
//! source's channels at its place, as the picture shader makes it.

use crate::Settings;
use crate::plain::{ACROSS, Mix};
use crate::plane::{Plane, Scratch};
use crate::simd::{self, Level};

/// A Y'CbCr matrix, by its coefficients KR and KB.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Matrix {
    /// Red's share of luma.
    pub kr: f64,
    /// Blue's.
    pub kb: f64,
}

/// What happens to colours, as `pieria_gpu::picture::Colour`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Colour {
    /// Nothing.
    #[default]
    Keep,
    /// R'G'B' stays as it is, and Y'CbCr is made of it with another matrix.
    Matrix {
        /// The pictures given are in this one.
        from: Matrix,
        /// Those put out in this one.
        to: Matrix,
    },
}

/// Three rows of a matrix over Y', Cb and Cr or R', G' and B'.
pub(crate) type Rows = [[f64; 3]; 3];

impl Matrix {
    /// Whether R'G'B' can be made of this matrix's Y'CbCr, and the other way round.
    pub(crate) fn usable(self) -> bool {
        let Self { kr, kb } = self;
        kr > 0.0 && kb > 0.0 && kr + kb < 1.0
    }

    /// R', G' and B' of E'Y, E'Cb and E'Cr.
    pub(crate) fn to_rgb(self) -> Rows {
        let Self { kr, kb } = self;
        let kg = 1.0 - kr - kb;
        let (cr, cb) = (2.0 * (1.0 - kr), 2.0 * (1.0 - kb));
        [
            [1.0, 0.0, cr],
            [1.0, -kb * cb / kg, -kr * cr / kg],
            [1.0, cb, 0.0],
        ]
    }

    /// E'Y, E'Cb and E'Cr of R', G' and B'.
    pub(crate) fn of_rgb(self) -> Rows {
        let Self { kr, kb } = self;
        let kg = 1.0 - kr - kb;
        let (cr, cb) = (2.0 * (1.0 - kr), 2.0 * (1.0 - kb));
        [
            [kr, kg, kb],
            [-kr / cb, -kg / cb, 0.5],
            [0.5, -kg / cr, -kb / cr],
        ]
    }
}

/// `a` after `b`.
pub(crate) fn product(a: &Rows, b: &Rows) -> Rows {
    let [x, y, z] = *b;
    a.map(|[p, q, r]| {
        let mut row = [0.0; 3];
        for (out, ((x, y), z)) in row.iter_mut().zip(x.iter().zip(y).zip(z)) {
            *out = p * x + q * y + r * z;
        }
        row
    })
}

/// How a channel's samples stand for its values: so many to 1, and the one that is 0.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Codes {
    pub(crate) one: f64,
    pub(crate) zero: f64,
}

/// The codes of luma and of chroma at 8 bits, each 1 or [`FINE`] steps.
pub(crate) fn codes(full_range: bool, one: f64) -> [Codes; 2] {
    let (luma, chroma, black) = match full_range {
        true => (255.0, 255.0, 0.0),
        false => (219.0, 224.0, 16.0),
    };
    let code = |wide: f64, zero: f64| Codes {
        one: wide * one,
        zero: zero * one,
    };
    [code(luma, black), code(chroma, 128.0)]
}

/// Steps of [`Plane::row`]'s samples to one of 8 bits.
pub(crate) const FINE: f64 = 64.0;

/// The codes of the source's luma and chroma in [`Plane::row`]'s samples. At 10 bits the full
/// range ends at 1023, a little further than 8 bits' 255.
pub(crate) fn source_codes(settings: &Settings) -> [Codes; 2] {
    let [mut luma, mut chroma] = codes(settings.full_range, FINE);
    if settings.full_range && settings.depth > 8 {
        let full = 1023.0 * FINE / 4.0;
        (luma.one, chroma.one) = (full, full);
    }
    [luma, chroma]
}

impl Mix {
    /// The code of `to` for what `row` makes of the values three samples of `from` stand for.
    pub(crate) fn new(row: [f64; 3], from: [Codes; 3], to: Codes) -> Self {
        let one = f64::from(1 << ACROSS);
        let mut bias = (to.zero + 0.5) * one;
        let mut by = [0; 3];
        for ((by, k), from) in by.iter_mut().zip(row).zip(from) {
            *by = (k * to.one / from.one * one).round() as i16;
            bias -= f64::from(*by) * from.zero;
        }
        Self {
            by,
            bias: bias.round() as i32,
        }
    }
}

/// The way of pictures whose matrix changes. A change of matrix leaves greys as they are, so
/// luma's place in chroma's sums is empty.
#[derive(Debug, Clone)]
pub(crate) struct Coloured {
    luma: Plane,
    /// Chroma where the output's luma samples are, and where its chroma samples are.
    chroma: [Plane; 2],
    mixes: [Mix; 3],
    /// A row of each channel.
    rows: [Vec<i16>; 3],
    /// A row of Cb or Cr put out.
    out: Vec<u8>,
}

impl Coloured {
    pub(crate) fn new(settings: &Settings, from: Matrix, to: Matrix) -> Self {
        let [y, cb, cr] = product(&to.of_rgb(), &from.to_rgb());
        let [luma, chroma] = source_codes(settings);
        let given = [luma, chroma, chroma];
        let [to_luma, to_chroma] = codes(settings.full_range, 1.0);
        let wide = settings.output[0] as usize;
        Self {
            luma: Plane::placed(settings, false, false),
            chroma: [false, true].map(|at_chroma| Plane::placed(settings, true, at_chroma)),
            mixes: [
                Mix::new(y, given, to_luma),
                Mix::new(cb, given, to_chroma),
                Mix::new(cr, given, to_chroma),
            ],
            rows: [(); 3].map(|()| vec![0; wide]),
            out: vec![0; wide.div_ceil(2)],
        }
    }

    /// Makes `picture`, samples of `bytes` each, into `out`.
    pub(crate) fn picture(
        &mut self,
        (picture, bytes): (&[u8], usize),
        out: &mut [u8],
        scratch: &mut Scratch,
        level: Level,
    ) {
        let [wide, high] = self.luma.size;
        let (luma, chroma) = picture.split_at(wide * high * bytes);
        let [wide, high] = self.luma.output();
        let (luma_out, chroma_out) = out.split_at_mut(wide * high);
        let [at_luma, at_chroma] = &self.chroma;
        let [to_y, to_cb, to_cr] = &self.mixes;
        for (y, out) in luma_out.chunks_exact_mut(wide).enumerate() {
            let [first, others @ ..] = &mut self.rows;
            self.luma.row(
                y,
                (luma, bytes),
                std::slice::from_mut(first),
                (scratch, level),
            );
            at_luma.row(y, (chroma, bytes), others, (scratch, level));
            simd::mix(level, self.rows.each_ref().map(Vec::as_slice), to_y, out);
        }
        for (y, out) in chroma_out.chunks_exact_mut(2 * self.out.len()).enumerate() {
            let [_, others @ ..] = &mut self.rows;
            at_chroma.row(y, (chroma, bytes), others, (scratch, level));
            for (channel, by) in [to_cb, to_cr].into_iter().enumerate() {
                simd::mix(
                    level,
                    self.rows.each_ref().map(Vec::as_slice),
                    by,
                    &mut self.out,
                );
                for (at, s) in out.iter_mut().skip(channel).step_by(2).zip(&self.out) {
                    *at = *s;
                }
            }
        }
    }
}
