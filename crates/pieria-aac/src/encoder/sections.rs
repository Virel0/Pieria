//! Choosing each band's code book and cutting a group's bands into sections, for the fewest
//! bits: a search over the bands in order, keeping for each book the cheapest way to end a band
//! in a section of it, either carrying on that book's section or starting a new one. A band of
//! zeros takes book 0 for nothing, or a spectral book's zero codewords (and a scale factor equal
//! to the band's before) where that saves a section; a noise band takes book 13.

use super::codes::{book, first_book};

/// The books searched: 0, spectral books 1 to 11, and 13, the noise bands' (12 is never
/// used).
const BOOKS: usize = 14;

/// The noise bands' book.
pub(crate) const NOISE_BOOK: u8 = 13;

/// A band's bits in each book; `u32::MAX` where the book can't hold it.
type Costs = [u32; BOOKS];

/// Marks, in a band's largest magnitude, a band of zeros whose scale factor is coded: it takes a
/// spectral book, as book 0 has none.
pub(crate) const KEPT_ZEROS: i32 = -1;

/// Marks, in a band's largest magnitude, a noise band: it takes book 13, and no spectral bits.
pub(crate) const NOISE_BAND: i32 = -2;

/// The bits of each band's lines (`lines(b)`, with largest magnitude `most[b]`) in each book
/// worth trying: book 0 for zeros, the smallest pair of books that holds the band and the pair
/// after it.
fn costs(lines: &[&[i32]], most: &[i32], out: &mut Vec<Costs>) {
    out.clear();
    for (&lines, &most) in lines.iter().zip(most) {
        let mut c = [u32::MAX; BOOKS];
        if most == NOISE_BAND {
            if let Some(slot) = c.get_mut(usize::from(NOISE_BOOK)) {
                *slot = 0;
            }
        } else if most <= 0 {
            // The zero codewords, and for a band of zeros whose scale factor isn't coded, one bit
            // for a difference of 0 from the band before; or book 0.
            let kept = most == KEPT_ZEROS;
            if !kept {
                c[0] = 0;
            }
            for (b, slot) in c.iter_mut().enumerate().skip(1) {
                if let Some(book) = book(b as u8) {
                    *slot = book.zeros(lines.len()) + u32::from(!kept);
                }
            }
        } else {
            let first = usize::from(first_book(most));
            for (b, slot) in c.iter_mut().enumerate().skip(first).take(4) {
                if let Some(book) = book(b as u8) {
                    *slot = book.bits(lines);
                }
            }
        }
        out.push(c);
    }
}

/// The cheapest way found to end a band in a section of one book: its bits so far, the
/// section's length, and where the section came from: the same book's section carried on, or
/// (at [`NEW`] or more) a new one after a section of book `from - NEW`.
#[derive(Debug, Clone, Copy)]
struct End {
    bits: u32,
    len: u32,
    from: u8,
}

/// Where [`End::from`] marks a new section.
const NEW: u8 = BOOKS as u8;

const NONE: End = End {
    bits: u32::MAX,
    len: 0,
    from: 0,
};

/// The cheapest end in a band's ends, and its book.
fn cheapest(ends: &[End; BOOKS]) -> (usize, End) {
    ends.iter()
        .copied()
        .enumerate()
        .min_by_key(|(_, e)| e.bits)
        .unwrap_or((0, NONE))
}

/// Every band's ends in each book, from the bands' costs, section lengths taking `width`-bit
/// fields escaped at `escape`.
fn ends(costs: &[Costs], width: u32, escape: u32, out: &mut Vec<[End; BOOKS]>) {
    out.clear();
    for c in costs {
        let previous = out.last().copied();
        let (after, start_from) = match &previous {
            Some(p) => {
                let (k, e) = cheapest(p);
                (e.bits, NEW + k as u8)
            }
            None => (0, NEW),
        };
        let mut now = [NONE; BOOKS];
        for (k, (&cost, slot)) in c.iter().zip(now.iter_mut()).enumerate() {
            if cost == u32::MAX {
                continue;
            }
            let start = End {
                bits: after.saturating_add(4 + width).saturating_add(cost),
                len: 1,
                from: start_from,
            };
            *slot = start;
            let Some(prev) = previous
                .as_ref()
                .and_then(|p| p.get(k))
                .filter(|e| e.len > 0)
            else {
                continue;
            };
            let extra = if (prev.len + 1) % escape == 0 {
                width
            } else {
                0
            };
            let carry = prev.bits.saturating_add(cost + extra);
            if carry <= start.bits {
                *slot = End {
                    bits: carry,
                    len: prev.len + 1,
                    from: k as u8,
                };
            }
        }
        out.push(now);
    }
}

/// Chooses the books of one group's bands, whose lines `lines(b)` have largest magnitudes
/// `most`, into `books`; gives the bits of the section data and the spectral data. Short windows
/// (`short`) count section lengths in 3 bits, long ones in 5.
pub(crate) fn choose(
    lines: &[&[i32]],
    most: &[i32],
    short: bool,
    work: &mut Work,
    books: &mut [u8],
) -> u32 {
    let (width, escape) = if short { (3, 7) } else { (5, 31) };
    costs(lines, most, &mut work.costs);
    ends(&work.costs, width, escape, &mut work.ends);
    let Some(last) = work.ends.last() else {
        return 0;
    };
    let (mut k, end) = cheapest(last);
    for (b, ends) in work.ends.iter().enumerate().rev() {
        if let Some(slot) = books.get_mut(b) {
            *slot = k as u8;
        }
        let from = ends.get(k).map_or(0, |e| e.from);
        if from >= NEW {
            k = usize::from(from - NEW);
        }
    }
    end.bits
}

/// The search's work space, reused.
#[derive(Debug, Default, Clone)]
pub(crate) struct Work {
    costs: Vec<Costs>,
    ends: Vec<[End; BOOKS]>,
}

/// The section data's bits for `books` (one group), and calls `each` with every section's book
/// and length.
pub(crate) fn sections(books: &[u8], mut each: impl FnMut(u8, usize)) {
    let mut at = 0;
    while let Some(&book) = books.get(at) {
        let len = books
            .get(at..)
            .unwrap_or_default()
            .iter()
            .take_while(|&&b| b == book)
            .count();
        each(book, len);
        at += len;
    }
}

/// The bits a section of `len` bands takes in its header: the book and the length's fields.
#[cfg(test)]
pub(crate) fn header_bits(len: usize, short: bool) -> u32 {
    let (width, escape) = if short { (3u32, 7usize) } else { (5, 31) };
    4 + width * (len / escape + 1) as u32
}

/// The spectral bits of `lines` in `book` (0 for book 0).
#[cfg(test)]
pub(crate) fn spectral_bits(book: u8, lines: &[i32]) -> u32 {
    super::codes::book(book).map_or(0, |b| b.bits(lines))
}

#[cfg(test)]
mod tests;
