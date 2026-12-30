// Ported from libmpcdec, Copyright (c) 2005-2009, The Musepack Development Team, under the
// 3-clause BSD licence in this crate's LICENSE-MUSEPACK.
//! A frame of stream version 8. A packet's first frame is a key frame, which builds on nothing
//! before it but the noise.

use crate::bits::Bits;
use crate::frame::{Band, Frame, SLOTS, Side};
use crate::header::Info;
use crate::tables::{Book, MIDDLE, Sv8, sv8};

/// Reads a frame's bits. Every code has a meaning, so nothing in it can be wrong but its length.
pub(crate) fn read(frame: &mut Frame, bits: &mut Bits<'_>, info: &Info, key: bool) {
    let books = sv8();
    let most = info.max_band + 1;
    let count = if key {
        for side in frame.bands.iter_mut().flat_map(|band| &mut band.sides) {
            side.whole = true;
        }
        bits.up_to(most as u32) as usize
    } else {
        let count = frame.count as i32 + books.bands.read(bits);
        usize::try_from(if count > 32 { count - 33 } else { count }).unwrap_or(0)
    };
    frame.count = count;
    frame.silence();
    let Frame { bands, noise, .. } = frame;
    let bands = bands.get_mut(..count).unwrap_or_default();
    quantizers(bands, bits, books);
    if info.mid_side {
        mid_side(bands, bits, books);
    }
    for band in bands.iter_mut() {
        shared(band, bits, books);
    }
    for side in sides(bands) {
        scale(side, bits, books);
    }
    for side in sides(bands) {
        match side.quantizer {
            -1 => noise.fill(&mut side.samples),
            1 => sparse(&mut side.samples, bits, books),
            _ => samples(side, bits, books),
        }
    }
}

/// The channels of `bands` that have samples, band by band.
fn sides(bands: &mut [Band]) -> impl Iterator<Item = &mut Side> {
    let sides = bands.iter_mut().flat_map(|band| &mut band.sides);
    sides.filter(|side| side.quantizer != 0)
}

/// The quantizers, from the highest band down, each a step from the one above it.
fn quantizers(bands: &mut [Band], bits: &mut Bits<'_>, books: &Sv8) {
    let mut above = [0; 2];
    for band in bands.iter_mut().rev() {
        for (side, above) in band.sides.iter_mut().zip(&mut above) {
            let [low, high] = &books.quantizer;
            let book = if *above > 2 { high } else { low };
            let quantizer = *above + book.read(bits);
            *above = if quantizer > 15 {
                quantizer - 17
            } else {
                quantizer
            };
            side.quantizer = *above;
        }
    }
}

/// Which of the bands with samples hold mid and side: how many, then which, or which don't where
/// those are fewer.
fn mid_side(bands: &mut [Band], bits: &mut Bits<'_>, books: &Sv8) {
    let used = bands.iter().filter(|band| band.used()).count() as u32;
    let count = bits.up_to(used);
    let mut which = match count {
        0 => 0,
        _ if count == used => 0,
        _ => bits.choice(&books.ways, count.min(used - count), used),
    };
    if count * 2 > used {
        which = !which;
    }
    for band in bands.iter_mut().rev().filter(|band| band.used()) {
        band.mid_side = which & 1 == 1;
        which >>= 1;
    }
}

/// Which scale factors of a band are the same, for its channels with samples.
fn shared(band: &mut Band, bits: &mut Bits<'_>, books: &Sv8) {
    let [one, two] = &books.shared;
    let [left, right] = &mut band.sides;
    match (left.quantizer != 0, right.quantizer != 0) {
        (true, true) => {
            let both = two.read(bits);
            left.shared = both >> 2;
            right.shared = both & 3;
        }
        (true, false) => left.shared = one.read(bits),
        (false, true) => right.shared = one.read(bits),
        (false, false) => {}
    }
}

/// A band's three scale factors: the first whole after a key frame starts, or a step from the
/// frame before's last; the others steps, but for those the same as the one before.
fn scale(side: &mut Side, bits: &mut Bits<'_>, books: &Sv8) {
    let [within, from_last] = &books.scale;
    let step = |before: i32, step: i32| ((before - 25 + step) & 127) - 6;
    let [first, second, third] = &mut side.scale;
    *first = if side.whole {
        side.whole = false;
        bits.read(7) as i32 - 6
    } else {
        let mut by = from_last.read(bits);
        if by == 64 {
            by += bits.read(6) as i32;
        }
        step(*third, by)
    };
    let mut next = |before: i32, same: bool| {
        if same {
            return before;
        }
        let mut by = within.read(bits);
        if by == 31 {
            by = 64 + bits.read(6) as i32;
        }
        step(before, by)
    };
    *second = next(*first, side.shared & 2 != 0);
    *third = next(*second, side.shared & 1 != 0);
}

/// The samples of quantizer 1, which are -1, 0 or 1: for each half, how many aren't 0, which,
/// or which are where those are fewer, and their signs.
fn sparse(samples: &mut [i16; SLOTS], bits: &mut Bits<'_>, books: &Sv8) {
    const HALF: usize = SLOTS / 2;
    for half in samples.as_chunks_mut::<HALF>().0 {
        let count = books.q1.read(bits) as u32;
        let mut which = match count {
            1..18 => bits.choice(&books.ways, count.min(18 - count), 18),
            _ => 0,
        };
        if count > 9 {
            which = !which;
        }
        for (i, sample) in half.iter_mut().enumerate() {
            *sample = 0;
            if which >> (HALF - 1 - i) & 1 == 1 {
                *sample = (bits.read(1) as i16) * 2 - 1;
            }
        }
    }
}

/// The samples of a quantizer from 2 up.
fn samples(side: &mut Side, bits: &mut Bits<'_>, books: &Sv8) {
    let quantizer = side.quantizer as usize;
    match quantizer {
        2 => triples(&mut side.samples, bits, &books.q2),
        3 | 4 => {
            let [three, four] = &books.pairs;
            let book = if quantizer == 3 { three } else { four };
            for pair in side.samples.as_chunks_mut::<2>().0 {
                // Each in four bits, the first in the lower ones.
                let both = book.read(bits) as i16;
                *pair = [both << 12 >> 12, both >> 4];
            }
        }
        _ => match quantizer.checked_sub(5).and_then(|q| books.singles.get(q)) {
            Some(pair) => {
                let threshold = [1, 3, 4, 8].get(quantizer - 5).copied().unwrap_or(0);
                singles(&mut side.samples, bits, pair, threshold);
            }
            None => {
                let low = (quantizer as u32).saturating_sub(9);
                let middle = MIDDLE.get(quantizer).copied().unwrap_or(0);
                for sample in &mut side.samples {
                    let high = books.q9_up.read(bits) & 0xFF;
                    *sample = ((high << low | bits.read(low) as i32) - middle) as i16;
                }
            }
        },
    }
}

/// Three samples of quantizer 2 at a time, from the book the size of those before calls for.
fn triples(samples: &mut [i16; SLOTS], bits: &mut Bits<'_>, [low, high]: &[Book; 2]) {
    const THRESHOLD: u32 = 3;
    let mut size = 2 * THRESHOLD;
    for triple in samples.as_chunks_mut::<3>().0 {
        let mut code = if size > THRESHOLD { high } else { low }.read(bits) as i16;
        size >>= 1;
        for sample in triple {
            *sample = code % 5 - 2;
            code /= 5;
            size += u32::from(sample.unsigned_abs());
        }
    }
}

/// Single samples, each from the book the size of those before calls for.
fn singles(
    samples: &mut [i16; SLOTS],
    bits: &mut Bits<'_>,
    [low, high]: &[Book; 2],
    threshold: u32,
) {
    let mut size = 2 * threshold;
    for sample in samples {
        *sample = if size > threshold { high } else { low }.read(bits) as i16;
        size = (size >> 1) + u32::from(sample.unsigned_abs());
    }
}
