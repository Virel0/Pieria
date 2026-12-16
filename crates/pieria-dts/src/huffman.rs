//! The Huffman code books of ETSI TS 102 114, D.5, and their decoding. Each book is a table of
//! code lengths and codes, as printed, from which a decoding tree is built when the crate is
//! compiled: a code that two levels share, or that isn't a prefix code, fails the build.

use pieria_core::Error;

use crate::bits::Bits;

mod books129;
mod books65;
mod scales;
mod small;

use books65::*;
use books129::*;
use scales::*;
use small::*;

/// A level's code: its length in bits, 0 where the book has none, and its bits.
pub(crate) type Code = (u8, u16);

/// A child in a tree: a leaf if this bit is set, holding the level's index.
const LEAF: u16 = 0x8000;
/// A child no code leads to.
const NONE: u16 = 0xffff;
/// The longest code in any book.
const LONGEST: u32 = 16;

/// The decoding tree of `codes`: node 0 is the root, and each node holds its two children.
#[allow(
    clippy::indexing_slicing,
    reason = "a const fn can't use get_mut; an index out of range stops the build, as a book \
              that isn't a prefix code should"
)]
const fn tree<const N: usize>(codes: &[Code; N]) -> [[u16; 2]; N] {
    let mut nodes = [[NONE; 2]; N];
    let mut used = 1;
    let mut i = 0;
    while i < N {
        let (len, code) = codes[i];
        let mut node = 0;
        let mut depth = 0;
        while depth < len {
            let bit = ((code >> (len - 1 - depth)) & 1) as usize;
            let child = nodes[node][bit];
            if depth + 1 == len {
                assert!(child == NONE, "two codes share a prefix");
                nodes[node][bit] = LEAF | i as u16;
            } else {
                assert!(
                    child == NONE || child & LEAF == 0,
                    "a code is another's prefix"
                );
                if child == NONE {
                    nodes[node][bit] = used;
                    used += 1;
                }
                node = nodes[node][bit] as usize;
            }
            depth += 1;
        }
        i += 1;
    }
    nodes
}

/// Bits the first lookup of a code takes.
const FIRST: u32 = 8;

/// The first lookup of a tree: for each value of the next [`FIRST`] bits, the level they code
/// (`LEAF`, the code's length times 256, and the level's index), the node they lead to, or
/// [`NONE`].
#[allow(
    clippy::indexing_slicing,
    reason = "a const fn can't use get; nodes come from `tree`, which only links nodes it has"
)]
const fn lookup<const N: usize>(nodes: &[[u16; 2]; N]) -> [u16; 1 << FIRST] {
    let mut table = [NONE; 1 << FIRST];
    let mut prefix = 0;
    while prefix < 1 << FIRST {
        let mut node = 0;
        let mut depth = 0;
        while depth < FIRST {
            let child = nodes[node][(prefix >> (FIRST - 1 - depth)) & 1];
            depth += 1;
            if child == NONE {
                break;
            }
            if child & LEAF != 0 {
                table[prefix] = LEAF | (depth as u16) << 8 | (child & 0xff);
                break;
            }
            node = child as usize;
            if depth == FIRST {
                table[prefix] = child;
            }
        }
        prefix += 1;
    }
    table
}

/// A code book ready to decode: its first lookup and its tree.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Book(&'static [u16; 1 << FIRST], &'static [[u16; 2]]);

impl Book {
    /// Reads one code and gives its level's index in the book.
    #[inline]
    pub(crate) fn index(self, r: &mut Bits<'_>) -> Result<u32, Error> {
        let bits = r.peek(LONGEST);
        let first = self
            .0
            .get((bits >> (LONGEST - FIRST)) as usize)
            .copied()
            .unwrap_or(NONE);
        if first != NONE && first & LEAF != 0 {
            r.skip(usize::from((first >> 8) & 0x1f))?;
            return Ok(u32::from(first & 0xff));
        }
        let mut node = usize::from(first);
        for used in FIRST + 1..=LONGEST {
            let bit = (bits >> (LONGEST - used)) & 1;
            let child = self
                .1
                .get(node)
                .and_then(|n| n.get(bit as usize))
                .copied()
                .unwrap_or(NONE);
            if child == NONE {
                break;
            }
            if child & LEAF != 0 {
                r.skip(used as usize)?;
                return Ok(u32::from(child & !LEAF));
            }
            node = usize::from(child);
        }
        Err(r.invalid("a DTS Huffman code that its code book doesn't have"))
    }

    /// Reads one code of a book of signed levels, listed 0, 1, −1, 2, −2 and so on.
    pub(crate) fn signed(self, r: &mut Bits<'_>) -> Result<i32, Error> {
        let index = self.index(r)? as i32;
        Ok(if index & 1 == 1 {
            (index + 1) >> 1
        } else {
            -(index >> 1)
        })
    }
}

/// Builds the trees of the named books as statics and a [`Book`] for each, under the same names.
macro_rules! books {
    ($($name:ident),* $(,)?) => {
        $(
            pub(super) const $name: Book = {
                static TREE: [[u16; 2]; super::$name.len()] = tree(&super::$name);
                static FIRST: [u16; 1 << super::FIRST] = lookup(&TREE);
                Book(&FIRST, &TREE)
            };
        )*
    };
}

mod built {
    //! A [`Book`] for each table, under the table's name.
    use super::{Book, lookup, tree};
    books!(
        A3, A4, B4, C4, D4, A5, B5, C5, A7, B7, C7, A9, B9, C9, A12, B12, C12, D12, E12, A13, B13,
        C13, A17, B17, C17, D17, E17, F17, G17, A25, B25, C25, D25, E25, F25, G25, A33, B33, C33,
        D33, E33, F33, G33, A65, B65, C65, D65, E65, F65, G65, SA129, SB129, SC129, SD129, SE129,
        A129, B129, C129, D129, E129, F129, G129,
    );

    /// The books for transient modes, by `THUFF` (table 5-23).
    pub(super) const TMODE: [Book; 4] = [A4, B4, C4, D4];
    /// The books for bit allocation indexes, by `BHUFF` 0 to 4 (table 5-25).
    pub(super) const ABITS: [Book; 5] = [A12, B12, C12, D12, E12];
    /// The books for scale factors, by `SHUFF` 0 to 4 (table 5-24).
    pub(super) const SCALES: [Book; 5] = [SA129, SB129, SC129, SD129, SE129];
    /// The books for X96's bit allocation index differences, by `BHUFF96` 0 to 6, without and
    /// with `HIGHRESFLAG96K` (table 6-7).
    pub(super) const ABITS96: [[Book; 7]; 2] = [
        [A17, B17, C17, D17, E17, F17, G17],
        [A33, B33, C33, D33, E33, F33, G33],
    ];
    /// The Huffman books for subband samples, by `ABITS` 1 to 10 and `SEL` (table 5-26).
    pub(super) const AUDIO: [&[Book]; 10] = [
        &[A3],
        &[A5, B5, C5],
        &[A7, B7, C7],
        &[A9, B9, C9],
        &[A13, B13, C13],
        &[A17, B17, C17, D17, E17, F17, G17],
        &[A25, B25, C25, D25, E25, F25, G25],
        &[A33, B33, C33, D33, E33, F33, G33],
        &[A65, B65, C65, D65, E65, F65, G65],
        &[A129, B129, C129, D129, E129, F129, G129],
    ];
}

/// The book for transient modes that `THUFF` names.
pub(crate) fn tmode(thuff: u8) -> Option<Book> {
    built::TMODE.get(usize::from(thuff)).copied()
}

/// The book for bit allocation indexes that `BHUFF` names, if it names one.
pub(crate) fn abits(bhuff: u8) -> Option<Book> {
    built::ABITS.get(usize::from(bhuff)).copied()
}

/// The book for X96's bit allocation index differences that `BHUFF96` names, if it names one.
pub(crate) fn abits96(bhuff: u8, highres: bool) -> Option<Book> {
    built::ABITS96
        .get(usize::from(highres))?
        .get(usize::from(bhuff))
        .copied()
}

/// The book for scale factors that `SHUFF` names, if it names one.
pub(crate) fn scales(shuff: u8) -> Option<Book> {
    built::SCALES.get(usize::from(shuff)).copied()
}

/// The Huffman book for the subband samples of quantizer `abits` that `sel` names, if it names
/// one: `None` where it names a block code or none, or the quantizer has none.
pub(crate) fn audio(abits: u8, sel: u8) -> Option<Book> {
    let group = built::AUDIO.get(usize::from(abits).checked_sub(1)?)?;
    group.get(usize::from(sel)).copied()
}

/// The printed tables, for the tests' frame writer: the same books by the same selectors.
#[cfg(test)]
pub(crate) mod printed {
    use super::*;

    /// The codes for transient modes that `THUFF` names.
    pub(crate) fn tmode(thuff: u8) -> &'static [Code] {
        [&A4, &B4, &C4, &D4][usize::from(thuff)]
    }

    /// The codes for bit allocation indexes 1 to 12 that `BHUFF` names.
    pub(crate) fn abits(bhuff: u8) -> &'static [Code] {
        [&A12, &B12, &C12, &D12, &E12][usize::from(bhuff)]
    }

    /// The codes for scale factor differences that `SHUFF` names.
    pub(crate) fn scales(shuff: u8) -> &'static [Code] {
        [&SA129, &SB129, &SC129, &SD129, &SE129][usize::from(shuff)]
    }

    /// The codes for subband samples of quantizer `abits` that `sel` names.
    pub(crate) fn audio(abits: u8, sel: u8) -> &'static [Code] {
        let groups: [&[&[Code]]; 10] = [
            &[&A3],
            &[&A5, &B5, &C5],
            &[&A7, &B7, &C7],
            &[&A9, &B9, &C9],
            &[&A13, &B13, &C13],
            &[&A17, &B17, &C17, &D17, &E17, &F17, &G17],
            &[&A25, &B25, &C25, &D25, &E25, &F25, &G25],
            &[&A33, &B33, &C33, &D33, &E33, &F33, &G33],
            &[&A65, &B65, &C65, &D65, &E65, &F65, &G65],
            &[&A129, &B129, &C129, &D129, &E129, &F129, &G129],
        ];
        groups[usize::from(abits) - 1][usize::from(sel)]
    }
}

#[cfg(test)]
mod tests;
