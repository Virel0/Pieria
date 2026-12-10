//! A frame and channel ready to write: its books, chosen for the fewest bits, its scale factors
//! and values, and the bits they take; and writing it as a channel stream, in the layout
//! `docs/observations/aac-syntax.md` records.

use super::analysis::Band;
use super::codes::{book, scale_bits, write_scale};
use super::mdct::SHORT;
use super::quantize::Quantized;
use super::sections::{self, KEPT_ZEROS, Work, choose};
use super::tns::Shaping;
use super::writer::Writer;
use crate::ics::Info;
use crate::tables::UNIT_SCALE_FACTOR;

/// The global gain written where no band has a scale factor.
const SILENT_GAIN: u8 = 100;

/// A channel coded.
#[derive(Debug, Clone)]
pub(crate) struct Coded {
    /// Its window information, max_sfb set.
    pub(crate) info: Info,
    pub(crate) global_gain: u8,
    /// Each band's book and scale factor, in the bands' order.
    pub(crate) books: Vec<u8>,
    pub(crate) scale_factors: Vec<i32>,
    /// Its temporal noise shaping.
    pub(crate) tns: Shaping,
    /// The bits of its stream but ics_info.
    pub(crate) bits: u32,
}

/// The bits of ics_info.
pub(crate) fn info_bits(info: &Info) -> u32 {
    if info.sequence == SHORT { 15 } else { 11 }
}

/// The bands coded: those below `max_sfb` in each group.
pub(crate) fn max_sfb(bands: &[Band], q: &Quantized) -> usize {
    bands
        .iter()
        .zip(q.exponents.iter().zip(&q.most))
        .filter(|(_, (e, m))| e.is_some() || **m > 0)
        .map(|(b, _)| usize::from(b.band) + 1)
        .max()
        .unwrap_or(0)
}

/// Codes quantized `q` of `bands` with window information `info`, `max_sfb` bands in each
/// group: chooses the books and counts the bits.
pub(crate) fn code(
    info: Info,
    bands: &[Band],
    q: &Quantized,
    max_sfb: usize,
    work: &mut Work,
) -> Coded {
    let mut coded = Coded {
        info: Info { max_sfb, ..info },
        global_gain: SILENT_GAIN,
        books: vec![0; bands.len()],
        scale_factors: vec![0; bands.len()],
        tns: Shaping::default(),
        bits: 8 + 3,
    };
    let short = info.sequence == SHORT;
    let mut lines: Vec<&[i32]> = Vec::with_capacity(bands.len());
    let mut most: Vec<i32> = Vec::with_capacity(bands.len());
    let mut at = 0;
    while at < bands.len() {
        let group = bands.get(at).map_or(0, |b| b.group);
        let count = bands
            .get(at..)
            .unwrap_or_default()
            .iter()
            .take_while(|b| b.group == group)
            .count();
        let coded_here = count.min(max_sfb);
        lines.clear();
        most.clear();
        for (i, b) in bands.iter().enumerate().skip(at).take(coded_here) {
            lines.push(q.values.get(b.start..b.end).unwrap_or_default());
            let m = q.most.get(i).copied().unwrap_or(0);
            let kept = m == 0 && q.exponents.get(i).is_some_and(Option::is_some);
            most.push(if kept { KEPT_ZEROS } else { m });
        }
        let books = coded.books.get_mut(at..at + coded_here).unwrap_or_default();
        coded.bits += choose(&lines, &most, short, work, books);
        // A group with fewer bands than max_sfb (none here) would need book 0 sections.
        at += count;
    }
    coded.bits += scale_factors(&mut coded, q);
    coded
}

/// Sets the global gain and each coded band's scale factor, a band of zeros given a spectral
/// book taking the one before; gives their bits.
fn scale_factors(coded: &mut Coded, q: &Quantized) -> u32 {
    let first = coded
        .books
        .iter()
        .zip(&q.exponents)
        .find_map(|(&b, e)| if b != 0 { *e } else { None });
    let Some(first) = first else {
        return 0;
    };
    let gain = first + UNIT_SCALE_FACTOR;
    coded.global_gain = gain.clamp(0, 255) as u8;
    let mut before = gain;
    let mut bits = 0;
    for ((&b, e), sf) in coded
        .books
        .iter()
        .zip(&q.exponents)
        .zip(coded.scale_factors.iter_mut())
    {
        if b == 0 {
            continue;
        }
        // A band of zeros without an exponent is counted with its book, as a difference of 0.
        if let Some(e) = e {
            let now = e + UNIT_SCALE_FACTOR;
            bits += scale_bits(now - before);
            before = now;
        }
        *sf = before;
    }
    bits
}

/// Writes `coded`'s channel stream, with its ics_info where `with_info`, its values from `q`.
pub(crate) fn write(w: &mut Writer, coded: &Coded, bands: &[Band], q: &Quantized, with_info: bool) {
    w.put(u32::from(coded.global_gain), 8);
    if with_info {
        write_info(w, &coded.info);
    }
    write_sections(w, coded, bands);
    let max_sfb = coded.info.max_sfb;
    let coded_bands = || {
        bands
            .iter()
            .zip(coded.books.iter().zip(&coded.scale_factors))
            .filter(move |(b, (k, _))| usize::from(b.band) < max_sfb && **k != 0)
    };
    let mut before = i32::from(coded.global_gain);
    for (_, (_, &sf)) in coded_bands() {
        write_scale(w, sf - before);
        before = sf;
    }
    // No pulses, the TNS data, no gain control.
    w.put(0, 1);
    coded.tns.write(w, coded.info.sequence == SHORT);
    w.put(0, 1);
    for (b, (&k, _)) in coded_bands() {
        if let (Some(book), Some(lines)) = (book(k), q.values.get(b.start..b.end)) {
            book.write(w, lines);
        }
    }
}

/// Writes each group's sections.
fn write_sections(w: &mut Writer, coded: &Coded, bands: &[Band]) {
    let (width, escape) = if coded.info.sequence == SHORT {
        (3, 7)
    } else {
        (5, 31)
    };
    let max_sfb = coded.info.max_sfb;
    let mut books = Vec::with_capacity(max_sfb);
    for g in 0..coded.info.group_count {
        books.clear();
        books.extend(
            bands
                .iter()
                .zip(&coded.books)
                .filter(|(b, _)| usize::from(b.group) == g && usize::from(b.band) < max_sfb)
                .map(|(_, &k)| k),
        );
        sections::sections(&books, |book, mut len| {
            w.put(u32::from(book), 4);
            while len >= escape {
                w.put(escape as u32, width);
                len -= escape;
            }
            w.put(len as u32, width);
        });
    }
}

/// Writes ics_info.
pub(crate) fn write_info(w: &mut Writer, info: &Info) {
    w.put(0, 1);
    w.put(u32::from(info.sequence), 2);
    w.put(u32::from(info.shape), 1);
    if info.sequence == SHORT {
        w.put(info.max_sfb as u32, 4);
        // Bit i (from the top) set: window i + 1 is in window i's group.
        let mut grouping = 0u32;
        let mut window = 0;
        for &size in info.groups.iter().take(info.group_count) {
            for i in 1..usize::from(size) {
                grouping |= 1 << (6 - (window + i - 1));
            }
            window += usize::from(size);
        }
        w.put(grouping, 7);
    } else {
        w.put(info.max_sfb as u32, 6);
        w.put(0, 1);
    }
}

#[cfg(test)]
mod tests;
