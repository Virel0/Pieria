//! Pictures whose colours change on the way: every output sample is made of all three of the
//! source's channels at its place, as the picture shader makes it.

use pieria_core::Error;

use crate::Settings;
use crate::hdr::Hdr;
use crate::plain::{ACROSS, Mix};
use crate::plane::{Plane, Scratch, Source};
use crate::share::among;
use crate::simd::{self, Level};
use crate::tone::{Coding, NOT_CODED, Tone};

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
    /// HDR pictures with BT.2020's primaries and matrix become narrow-range SDR ones with
    /// BT.709's, shown with BT.1886's gamma of 2.4.
    ToneMap {
        /// The transfer of the pictures given.
        transfer: Transfer,
        /// The black and the white of the light to make room for, in cd/m2, as
        /// `pieria_gpu::picture::Light::range` gives them for PQ; 0 and 1,000 for HLG.
        range: [f64; 2],
        /// The SDR display's white, in cd/m2.
        target: f64,
    },
    /// Pictures coded otherwise than as Y'CbCr ([`crate::Scaler::code`] says how) become HDR10's, whose
    /// samples have 10 bits, as P010 has them: PQ in the narrow range, with BT.2020's primaries and
    /// matrix.
    Hdr10,
}

impl Colour {
    /// Whether its numbers can be worked with.
    pub(crate) fn usable(&self) -> bool {
        match self {
            Self::Keep | Self::Hdr10 => true,
            Self::Matrix { from, to } => from.usable() && to.usable(),
            Self::ToneMap {
                range: [black, white],
                target,
                ..
            } => {
                let shown = 1.0..=10_000.0;
                let light = shown.contains(white) && shown.contains(target);
                light && *black >= 0.0 && black < white && black < target
            }
        }
    }
}

/// An HDR transfer function, BT.2100's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transfer {
    /// Perceptual quantization.
    Pq,
    /// Hybrid log-gamma.
    Hlg,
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

/// The largest value of `depth` bits in those samples.
pub(crate) fn largest(depth: u8) -> f64 {
    let steps = f64::from(1u32 << (depth - 8));
    (256.0 * steps - 1.0) * FINE / steps
}

/// The codes of the source's luma and chroma in [`Plane::row`]'s samples. The full range ends at 1023
/// at 10 bits and at 4095 at 12, a little further than 8 bits' 255.
pub(crate) fn source_codes(settings: &Settings) -> [Codes; 2] {
    let [mut luma, mut chroma] = codes(settings.full_range, FINE);
    if settings.full_range {
        let full = largest(settings.depth);
        (luma.one, chroma.one) = (full, full);
    }
    [luma, chroma]
}

impl Mix {
    /// The code of `to` for what `row` makes of the values three samples of `from` stand for.
    pub(crate) fn new(row: [f64; 3], from: [Codes; 3], to: Codes) -> Self {
        Self::to(ACROSS, row, from, to)
    }

    /// The same where the last shift drops `bits`.
    pub(crate) fn to(bits: i32, row: [f64; 3], from: [Codes; 3], to: Codes) -> Self {
        let one = f64::from(1 << bits);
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

/// What the samples of three channels at one place become.
#[derive(Debug, Clone)]
enum Change {
    /// Luma, Cb and Cr of another matrix, which leaves greys as they are: chroma is made of chroma
    /// alone.
    Matrix([Mix; 3]),
    ToneMap(Tone),
    Hdr10(Hdr),
}

impl Change {
    /// The bytes of a sample put out.
    fn bytes(&self) -> usize {
        match self {
            Self::Matrix(_) | Self::ToneMap(_) => 1,
            Self::Hdr10(_) => 2,
        }
    }
}

/// The way of pictures whose colours change.
#[derive(Debug, Clone)]
pub(crate) struct Coloured {
    /// Luma where the output's luma samples are, and where its chroma samples are.
    luma: [Plane; 2],
    /// Chroma there.
    chroma: [Plane; 2],
    change: Change,
    /// What each thread writes to on the way.
    hands: Vec<Hand>,
}

/// One thread's rows.
#[derive(Debug, Clone)]
struct Hand {
    scratch: Scratch,
    /// A row of each channel.
    rows: [Vec<i16>; 3],
    /// A row of Cb and one of Cr put out.
    out: [Vec<u8>; 2],
}

/// Some rows of the output one after another: the first one's number, and their samples.
type Band<'a> = (usize, &'a mut [u8]);

impl Coloured {
    /// What `settings` ask for, if they change colours, on `threads` threads.
    pub(crate) fn new(settings: &Settings, threads: usize) -> Option<Self> {
        let [luma, chroma] = source_codes(settings);
        let change = match settings.colour {
            Colour::Keep => return None,
            Colour::Matrix { from, to } => {
                let [y, cb, cr] = product(&to.of_rgb(), &from.to_rgb());
                let [to_luma, to_chroma] = codes(settings.full_range, 1.0);
                Change::Matrix(
                    [(y, to_luma), (cb, to_chroma), (cr, to_chroma)]
                        .map(|(row, to)| Mix::new(row, [luma, chroma, chroma], to)),
                )
            }
            Colour::ToneMap {
                transfer,
                range: [black, white],
                target,
            } => {
                let range = [black, white, target];
                Change::ToneMap(Tone::new([luma, chroma], transfer, range))
            }
            Colour::Hdr10 => Change::Hdr10(Hdr::new()),
        };
        let wide = settings.output[0] as usize;
        let hand = Hand {
            scratch: Scratch::new(settings),
            rows: [(); 3].map(|()| vec![0; wide.next_multiple_of(2)]),
            out: [(); 2].map(|()| vec![0; wide.div_ceil(2)]),
        };
        let planes = |chroma| [false, true].map(|at| Plane::placed(settings, chroma, at));
        Some(Self {
            luma: planes(false),
            chroma: planes(true),
            change,
            hands: vec![hand; threads.clamp(1, settings.output[1].div_ceil(2) as usize)],
        })
    }

    /// Has pictures of `depth` bits taken as `coding` says.
    pub(crate) fn code(&mut self, coding: &Coding, depth: u8) -> Result<(), Error> {
        match &mut self.change {
            Change::ToneMap(tone) => tone.code(coding, largest(depth)),
            Change::Hdr10(hdr) => hdr.code(coding, largest(depth)),
            Change::Matrix(_) => Err(NOT_CODED),
        }
    }

    /// Makes the picture whose luma and chroma are given, samples of `depth` bits, into `out`, in as many equal shares as there are
    /// threads: the calling thread takes what those started leave.
    pub(crate) fn picture(
        &mut self,
        picture: ([Source<'_>; 2], u8),
        out: &mut [u8],
        level: Level,
    ) -> Result<(), Error> {
        if matches!(&self.change, Change::Hdr10(hdr) if !hdr.told()) {
            return Err(NOT_CODED);
        }
        let bytes = self.change.bytes();
        let [wide, high] = self.luma[0].output();
        let [wide_chroma, high_chroma] = self.chroma[1].output();
        let [wide, wide_chroma] = [wide, wide_chroma].map(|samples| samples * bytes);
        let (luma, chroma) = out.split_at_mut(wide * high);
        let mut hands = std::mem::take(&mut self.hands);
        let share = high_chroma.div_ceil(hands.len());
        let mut lumas = luma.chunks_mut(2 * share * wide);
        let mut chromas = chroma.chunks_mut(share * wide_chroma);
        let shares: Vec<(&mut Hand, [Band<'_>; 2])> = hands
            .iter_mut()
            .enumerate()
            .map(|(n, hand)| {
                let luma = lumas.next().unwrap_or_default();
                let chroma = chromas.next().unwrap_or_default();
                (hand, [(2 * n * share, luma), (n * share, chroma)])
            })
            .collect();
        let done = among(shares, |(hand, bands)| {
            hand.scratch.begin();
            self.bands(hand, picture, bands, level);
        });
        self.hands = hands;
        done
    }

    /// Makes one band of luma and one of chroma of `picture`, samples of `depth` bits.
    fn bands(
        &self,
        hand: &mut Hand,
        ([luma, chroma], depth): ([Source<'_>; 2], u8),
        [(luma_from, luma_out), (chroma_from, chroma_out)]: [Band<'_>; 2],
        level: Level,
    ) {
        let [at_luma, at_chroma] = &self.luma;
        let [wide, _] = at_luma.output();
        let Hand {
            scratch,
            rows,
            out: [cb, cr],
        } = hand;
        let mut fill = |rows: &mut [Vec<i16>; 3], y, [of_luma, of_chroma]: [Option<&Plane>; 2]| {
            let [first, others @ ..] = rows;
            if let Some(plane) = of_luma {
                let first = std::slice::from_mut(first);
                plane.row(y, (luma, depth), first, (scratch, level));
            }
            if let Some(plane) = of_chroma {
                plane.row(y, (chroma, depth), others, (scratch, level));
            }
        };
        let [of_luma, of_chroma] = &self.chroma;
        let bytes = self.change.bytes();
        for (y, out) in (luma_from..).zip(luma_out.chunks_exact_mut(wide * bytes)) {
            fill(rows, y, [Some(at_luma), Some(of_luma)]);
            let rows = rows.each_ref().map(Vec::as_slice);
            match &self.change {
                Change::Matrix([to_y, _, _]) => simd::mix(level, rows, to_y, out),
                Change::ToneMap(tone) => tone.row(level, rows, false, [out, &mut []]),
                Change::Hdr10(hdr) => hdr.row(rows, false, out),
            }
        }
        for (y, out) in (chroma_from..).zip(chroma_out.chunks_exact_mut(2 * cb.len() * bytes)) {
            match &self.change {
                Change::Matrix([_, to_cb, to_cr]) => {
                    fill(rows, y, [None, Some(of_chroma)]);
                    let rows = rows.each_ref().map(Vec::as_slice);
                    simd::mix(level, rows, to_cb, cb);
                    simd::mix(level, rows, to_cr, cr);
                }
                Change::ToneMap(tone) => {
                    fill(rows, y, [Some(at_chroma), Some(of_chroma)]);
                    let rows = rows.each_ref().map(Vec::as_slice);
                    tone.row(level, rows, true, [cb, cr]);
                }
                Change::Hdr10(hdr) => {
                    fill(rows, y, [Some(at_chroma), Some(of_chroma)]);
                    hdr.row(rows.each_ref().map(Vec::as_slice), true, out);
                    continue;
                }
            }
            let (pairs, _) = out.as_chunks_mut::<2>();
            for (pair, (cb, cr)) in pairs.iter_mut().zip(cb.iter().zip(&*cr)) {
                *pair = [*cb, *cr];
            }
        }
    }
}
