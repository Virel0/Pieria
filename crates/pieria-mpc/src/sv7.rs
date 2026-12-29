// Ported from libmpcdec, Copyright (c) 2005-2009, The Musepack Development Team, under the
// 3-clause BSD licence in this crate's LICENSE-MUSEPACK.
//! A frame of stream version 7.

use pieria_core::Error;

use crate::bits::Bits;
use crate::frame::{Band, Frame, Side};
use crate::header::Info;
use crate::tables::{Book, MIDDLE, Sv7, sv7};

/// The value of a scale factor that has run past every real one: its lowest byte is what counts.
const PAST: i32 = 0x8080;

/// Reads a frame's bits, or with `ahead` no more of them than the frames after it build on: its
/// quantizers and scale factors, and how much noise it takes.
pub(crate) fn read(
    frame: &mut Frame,
    bits: &mut Bits<'_>,
    info: &Info,
    ahead: bool,
) -> Result<(), Error> {
    let books = sv7();
    let Frame { bands, noise, .. } = frame;
    let bands = bands.get_mut(..=info.max_band).unwrap_or_default();
    let mut below = [None; 2];
    for band in bands.iter_mut() {
        quantizers(band, bits, &mut below, &books.header)?;
        if info.mid_side && band.used() {
            band.mid_side = bits.read(1) == 1;
        }
    }
    for side in sides(bands) {
        side.shared = books.shared.read(bits);
    }
    for side in sides(bands) {
        scale(side, bits, &books.scale);
    }
    for side in sides(bands) {
        if side.quantizer < 0 {
            noise.fill(&mut side.samples);
        } else if !ahead {
            samples(side, bits, books);
        }
    }
    Ok(())
}

/// The channels of `bands` that have samples, band by band.
fn sides(bands: &mut [Band]) -> impl Iterator<Item = &mut Side> {
    let sides = bands.iter_mut().flat_map(|band| &mut band.sides);
    sides.filter(|side| side.quantizer != 0)
}

/// A band's two quantizers, each written whole in the lowest band and as a step from the one in
/// `below` in the others.
fn quantizers(
    band: &mut Band,
    bits: &mut Bits<'_>,
    below: &mut [Option<i32>; 2],
    book: &Book,
) -> Result<(), Error> {
    for (side, below) in band.sides.iter_mut().zip(below) {
        let step = below.and_then(|below| match book.read(bits) {
            4 => None,
            step => Some(below + step),
        });
        side.quantizer = step.unwrap_or_else(|| bits.read(4) as i32);
        if !(-1..=17).contains(&side.quantizer) {
            return Err(Error::Invalid {
                at: 0,
                what: "a Musepack band's quantizer",
            });
        }
        *below = Some(side.quantizer);
    }
    Ok(())
}

/// A band's three scale factors, those that aren't the same as the one before as a step from it
/// or whole.
fn scale(side: &mut Side, bits: &mut Bits<'_>, book: &Book) {
    let [first, second, third] = &mut side.scale;
    let mut next = |before: i32| match book.read(bits) {
        8 => bits.read(6) as i32,
        step => before.wrapping_add(step),
    };
    *first = next(*third);
    *second = if side.shared < 2 {
        next(*first)
    } else {
        *first
    };
    *third = if side.shared & 1 == 0 {
        next(*second)
    } else {
        *second
    };
    for scale in &mut side.scale {
        if *scale > 1024 {
            *scale = PAST;
        }
    }
}

/// A band's samples.
fn samples(side: &mut Side, bits: &mut Bits<'_>, books: &Sv7) {
    let quantizer = side.quantizer as usize;
    let Some(pair) = quantizer.checked_sub(1).and_then(|q| books.samples.get(q)) else {
        let middle = MIDDLE.get(quantizer).copied().unwrap_or(0);
        for sample in &mut side.samples {
            *sample = (bits.read(quantizer as u32 - 1) as i32 - middle) as i16;
        }
        return;
    };
    let [first, second] = pair;
    let book = if bits.read(1) == 0 { first } else { second };
    // Three samples of three steps, or two of five, are one code: the first counts least.
    let (together, steps) = match quantizer {
        1 => (3, 3),
        2 => (2, 5),
        _ => {
            for sample in &mut side.samples {
                *sample = book.read(bits) as i16;
            }
            return;
        }
    };
    for group in side.samples.chunks_exact_mut(together) {
        let mut code = book.read(bits) as i16;
        for sample in group {
            *sample = code % steps - steps / 2;
            code /= steps;
        }
    }
}
