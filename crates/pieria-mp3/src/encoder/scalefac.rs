//! Coding scale factors (part 2, `docs/observations/mp3-scale.md`): the cheapest
//! `scalefac_compress` whose lengths hold every scale factor, MPEG-1's two lengths or MPEG-2's
//! measured runs; MPEG-1's `scfsi` groups a second long granule shares with the first; and
//! writing them in the decoder's order.

use std::sync::OnceLock;

use super::granule::Coded;
use super::writer::Writer;
use crate::tables::lsf::{LSF_LONG, LSF_LONG_PREFLAG, LSF_SHORT, LSF_SHORT_PREFLAG};
use crate::tables::scale::{MPEG1_LONG, MPEG1_SHORT, SCFSI_BANDS, SLEN};

/// Bits a value needs.
fn width(v: u8) -> u8 {
    (8 - v.leading_zeros()) as u8
}

/// A granule's scale factors in stream order: long bands 0 to 20, or short bands 0 to 11 with
/// each band's three windows in turn.
pub(crate) fn in_order(coded: &Coded) -> impl Iterator<Item = u8> + '_ {
    let short = coded.block_type == 2;
    let long = coded.long.iter().take(if short { 0 } else { 21 });
    let shorts = coded
        .short
        .iter()
        .take(if short { 12 } else { 0 })
        .flat_map(|w| w.iter());
    long.chain(shorts).copied()
}

/// MPEG-1: sets `scalefac_compress` and `part2` for `coded`, leaving out the long bands whose
/// `scfsi` group (bits of `scfsi`, first group highest) the first granule's give.
pub(crate) fn mpeg1(coded: &mut Coded, scfsi: u8) {
    let which: &[u8] = if coded.block_type == 2 {
        &MPEG1_SHORT
    } else {
        &MPEG1_LONG
    };
    let mut need = [0u8; 2];
    let mut count = [0u32; 2];
    for (place, (v, &w)) in in_order(coded).zip(which).enumerate() {
        if shared(coded.block_type, scfsi, place) {
            continue;
        }
        let k = usize::from(w == 2);
        if let (Some(n), Some(c)) = (need.get_mut(k), count.get_mut(k)) {
            *n = (*n).max(width(v));
            *c += 1;
        }
    }
    let [n1, n2] = need;
    let [c1, c2] = count;
    let best = SLEN
        .iter()
        .enumerate()
        .filter(|&(_, &(a, b))| a >= n1 && b >= n2)
        .min_by_key(|&(_, &(a, b))| c1 * u32::from(a) + c2 * u32::from(b));
    if let Some((index, &(a, b))) = best {
        coded.scalefac_compress = index as u16;
        coded.part2 = c1 * u32::from(a) + c2 * u32::from(b);
    }
}

/// Whether stream position `place` of a long granule is in a group `scfsi` shares.
fn shared(block_type: u8, scfsi: u8, place: usize) -> bool {
    if block_type == 2 || scfsi == 0 {
        return false;
    }
    SCFSI_BANDS
        .windows(2)
        .position(|r| matches!(r, [lo, hi] if (*lo..*hi).contains(&place)))
        .is_some_and(|group| scfsi & (8 >> group) != 0)
}

/// The largest scale factor MPEG-1 holds at each long band (stream order), and short band.
pub(crate) fn mpeg1_most(block_type: u8, place: usize) -> u8 {
    let which: &[u8] = if block_type == 2 {
        &MPEG1_SHORT
    } else {
        &MPEG1_LONG
    };
    // The longest lengths SLEN has: 4 bits for the first kind, 3 for the second.
    match which.get(place) {
        Some(1) => 15,
        Some(_) => 7,
        None => 0,
    }
}

/// One `scalefac_compress` value's lengths in stream order, and whether it takes `PRETAB`.
struct Choice {
    value: u16,
    lengths: Vec<u8>,
    bits: u32,
    preflag: bool,
}

/// The MPEG-2 and 2.5 choices for long (`short` false) and short blocks, cheapest first.
fn lsf_choices(short: bool) -> &'static [Choice] {
    static CHOICES: OnceLock<[Vec<Choice>; 2]> = OnceLock::new();
    let lists = CHOICES.get_or_init(|| {
        let make = |runs: &[u64; 512], flags: &[u64; 8], places: usize| {
            let mut list: Vec<Choice> = runs
                .iter()
                .enumerate()
                .map(|(c, &r)| {
                    let lengths: Vec<u8> = (0..4)
                        .flat_map(|i| {
                            let run = (r >> (16 * i)) & 0xFFFF;
                            std::iter::repeat_n((run >> 8) as u8, (run & 0xFF) as usize)
                        })
                        .take(places)
                        .collect();
                    let bits = lengths.iter().map(|&l| u32::from(l)).sum();
                    let preflag = flags.get(c / 64).is_some_and(|m| m >> (c % 64) & 1 == 1);
                    Choice {
                        value: c as u16,
                        lengths,
                        bits,
                        preflag,
                    }
                })
                .collect();
            list.sort_by_key(|c| c.bits);
            list
        };
        [
            make(&LSF_LONG, &LSF_LONG_PREFLAG, 21),
            make(&LSF_SHORT, &LSF_SHORT_PREFLAG, 36),
        ]
    });
    let [long, short_list] = lists;
    if short { short_list } else { long }
}

/// MPEG-2 and 2.5: the largest scale factor any `scalefac_compress` value holds at each stream
/// position.
pub(crate) fn lsf_most(block_type: u8, place: usize) -> u8 {
    let longest = lsf_choices(block_type == 2)
        .iter()
        .filter(|c| !c.preflag)
        .filter_map(|c| c.lengths.get(place).copied())
        .max()
        .unwrap_or(0);
    ((1u16 << longest) - 1) as u8
}

/// MPEG-2 and 2.5: sets `scalefac_compress` and `part2` for `coded`, with `preflag` as asked:
/// the cheapest value whose lengths hold every scale factor, or, where none does, the one that
/// falls shortest, with the scale factors cut to fit.
pub(crate) fn lsf(coded: &mut Coded) {
    let values: Vec<u8> = in_order(coded).collect();
    let short = coded.block_type == 2;
    let shortfall = |c: &Choice| -> u32 {
        values
            .iter()
            .zip(&c.lengths)
            .map(|(&v, &l)| u32::from(width(v).saturating_sub(l)))
            .sum()
    };
    let wanted = coded.preflag;
    let choices = lsf_choices(short).iter().filter(|c| c.preflag == wanted);
    let Some(best) = choices.min_by_key(|c| (shortfall(c), c.bits)) else {
        return;
    };
    coded.scalefac_compress = best.value;
    coded.part2 = best.bits;
    // Cut what doesn't fit.
    let cut = |v: &mut u8, l: u8| *v = (*v).min(((1u16 << l) - 1) as u8);
    if short {
        let slots = coded.short.iter_mut().take(12).flat_map(|w| w.iter_mut());
        for (v, &l) in slots.zip(&best.lengths) {
            cut(v, l);
        }
    } else {
        for (v, &l) in coded.long.iter_mut().zip(&best.lengths) {
            cut(v, l);
        }
    }
}

/// The lengths of `coded`'s scale factors in stream order.
fn lengths(coded: &Coded, lsf: bool) -> Vec<u8> {
    if lsf {
        let short = coded.block_type == 2;
        return lsf_choices(short)
            .iter()
            .find(|c| c.value == coded.scalefac_compress)
            .map(|c| c.lengths.clone())
            .unwrap_or_default();
    }
    let (a, b) = SLEN
        .get(usize::from(coded.scalefac_compress))
        .copied()
        .unwrap_or((0, 0));
    let which: &[u8] = if coded.block_type == 2 {
        &MPEG1_SHORT
    } else {
        &MPEG1_LONG
    };
    which.iter().map(|&w| if w == 1 { a } else { b }).collect()
}

/// Writes `coded`'s scale factors, leaving out the groups `scfsi` shares (MPEG-1).
pub(crate) fn write(w: &mut Writer, coded: &Coded, scfsi: u8, lsf: bool) {
    for (place, (v, &len)) in in_order(coded).zip(&lengths(coded, lsf)).enumerate() {
        if !lsf && shared(coded.block_type, scfsi, place) {
            continue;
        }
        w.put(u32::from(v), u32::from(len));
    }
}

#[cfg(test)]
mod tests;
