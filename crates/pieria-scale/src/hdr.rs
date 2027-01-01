//! Pictures of another coding than Y'CbCr ([`Coding`]) as HDR10's, sample by sample: BT.2100's PQ
//! signal of their light, with BT.2020's matrix, in the narrow range at 10 bits. Nothing is mapped:
//! what light there is stays.

use pieria_core::Error;

use crate::Matrix;
use crate::tone::{ByBits, Coded, Coding, LANES, Lanes, Table, pq_inverse, read, table};

/// How light is placed among its signals. Darker than the first place is less than a fiftieth of a
/// step of 10 bits.
type Light = ByBits<40, 6>;

/// BT.2020's matrix, in all but constant luminance.
const BT2020: Matrix = Matrix {
    kr: 0.2627,
    kb: 0.0593,
};

/// A sum of R', G' and B', each times its own weight, and what it starts from: a code of 10 bits.
type Code = ([f32; 3], f32);

/// What the samples of three channels at one place become.
#[derive(Debug, Clone)]
pub(crate) struct Hdr {
    coded: Option<Coded>,
    /// PQ's signal of light, as lines over it.
    signal: Table<[f32; 2], 4096>,
    /// Luma, Cb and Cr.
    out: [Code; 3],
}

impl Hdr {
    /// For pictures coded as [`Hdr::code`] will say.
    pub(crate) fn new() -> Self {
        let [y, cb, cr] = BT2020.of_rgb();
        // Half a step more, as what's made of the sum is cut off.
        let code = |row: [f64; 3], one: f64, zero: f32| (row.map(|k| (k * one) as f32), zero + 0.5);
        Self {
            coded: None,
            signal: table(Light::lines(pq_inverse).into_iter()),
            out: [
                code(y, 876.0, 64.0),
                code(cb, 896.0, 512.0),
                code(cr, 896.0, 512.0),
            ],
        }
    }

    /// Has samples, `one` of them 1, taken as `coding` says.
    pub(crate) fn code(&mut self, coding: &Coding, one: f64) -> Result<(), Error> {
        self.coded = Some(Coded::new(coding, one, self.coded.take())?);
        Ok(())
    }

    /// Whether it is known how the pictures are coded.
    pub(crate) fn told(&self) -> bool {
        self.coded.is_some()
    }

    /// Puts what `samples` of the source become in `out`, as P010 has it: luma alone, or Cb and Cr in
    /// turns (`chroma`).
    pub(crate) fn row(&self, samples: [&[i16]; 3], chroma: bool, out: &mut [u8]) {
        let Some(coded) = &self.coded else {
            return;
        };
        let [y, cb, cr] = &self.out;
        let (out, _) = out.as_chunks_mut::<2>();
        let each = if chroma { 2 } else { 1 };
        for (n, out) in out.chunks_mut(each * LANES).enumerate() {
            let taken = samples.map(|row| {
                let mut taken = [0; LANES];
                let row = row.get(n * LANES..).unwrap_or_default();
                taken.iter_mut().zip(row).for_each(|(at, s)| *at = *s);
                taken
            });
            let signal = coded.rgb(&taken).map(|light| self.signal(&light));
            if chroma {
                let codes = codes(&signal, cb).into_iter().zip(codes(&signal, cr));
                for (pair, (cb, cr)) in out.chunks_mut(2).zip(codes) {
                    pair.iter_mut()
                        .zip([cb, cr])
                        .for_each(|(at, code)| *at = code.to_le_bytes());
                }
            } else {
                out.iter_mut()
                    .zip(codes(&signal, y))
                    .for_each(|(at, code)| *at = code.to_le_bytes());
            }
        }
    }

    /// PQ's signal of `light`.
    fn signal(&self, light: &Lanes<f32>) -> Lanes<f32> {
        let mut lines = read(&self.signal, &light.map(Light::place)).into_iter();
        light.map(|light| {
            let [start, rise] = lines.next().unwrap_or_default();
            start + rise * light
        })
    }
}

/// The codes `by` makes of a signal, in the high bits of 16.
fn codes([r, g, b]: &[Lanes<f32>; 3], ([by_r, by_g, by_b], zero): &Code) -> Lanes<u16> {
    let mut out = [0; LANES];
    for (((out, r), g), b) in out.iter_mut().zip(r).zip(g).zip(b) {
        let code = by_r * r + by_g * g + by_b * b + zero;
        *out = (code as u16).min(1023) << 6;
    }
    out
}
