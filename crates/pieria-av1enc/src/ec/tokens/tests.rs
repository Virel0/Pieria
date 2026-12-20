use super::Tokens;
use crate::ec::tests::Lcg;
use crate::ec::{Sink, SymbolWriter};
use crate::restore::code::Bits;

/// CDFs of every length a tile uses, 3 to 17 entries, two of each, side by side as
/// `Cdfs::flat` lays a tile's out: the list, and where each starts with its length.
fn tables(rng: &mut Lcg) -> (Vec<u16>, Vec<(usize, usize)>) {
    let (mut flat, mut starts) = (Vec::new(), Vec::new());
    for len in (3..=17).chain(3..=17) {
        let mut cuts: Vec<u16> = (0..len - 2).map(|_| 1 + rng.below(32000) as u16).collect();
        cuts.sort_unstable();
        for i in 1..cuts.len() {
            cuts[i] = cuts[i].max(cuts[i - 1] + 1);
        }
        starts.push((flat.len(), len));
        flat.extend(cuts);
        flat.extend([32768, 0]);
    }
    (flat, starts)
}

/// `count` symbols, bits and edge splits given to `sink`, with the CDFs of `cdfs` at
/// `starts`.
fn give(sink: &mut impl Sink, cdfs: &mut [u16], starts: &[(usize, usize)], seed: u64, count: u32) {
    let mut rng = Lcg(seed);
    for _ in 0..count {
        let (at, len) = starts[rng.below(starts.len() as u32) as usize];
        match rng.below(12) {
            0 => sink.bool(rng.below(2) == 1),
            1 => {
                let bits = rng.below(33);
                sink.literal(bits, rng.next());
            }
            // A partition CDF has 5 or 11 entries.
            2 if len == 5 || len == 11 => sink.edge_split(&cdfs[at..at + len], rng.below(2) == 1),
            kind => {
                // Mostly the first symbols, sometimes any.
                let n = len as u32 - 1;
                let symbol = if kind < 7 { rng.below(2) } else { rng.below(n) };
                sink.symbol(symbol as usize, &mut cdfs[at..at + len]);
            }
        }
    }
}

#[test]
fn a_list_coded_later_gives_the_bytes_and_cdfs_of_coding_at_once() {
    for seed in 0..40 {
        let (start, starts) = tables(&mut Lcg(seed));
        // Past one chunk of the list on most seeds, and shorter ones too.
        let count = 50 + seed as u32 * 97;
        let mut at_once = start.clone();
        let mut w = SymbolWriter::new(true, usize::MAX);
        give(&mut w, &mut at_once, &starts, seed, count);
        let bytes = w.finish().unwrap();

        let mut places: Vec<u16> = (0..start.len() as u16).collect();
        let mut tokens = Tokens::default();
        give(&mut tokens, &mut places, &starts, seed, count);
        assert!(
            places.iter().copied().eq(0..start.len() as u16),
            "a list changes no CDF"
        );
        let mut later = start.clone();
        let mut w = SymbolWriter::new(true, usize::MAX);
        w.replay(&tokens, &mut later);
        assert_eq!(w.finish().unwrap(), bytes, "seed {seed}");
        assert_eq!(later, at_once, "seed {seed}");
        assert_ne!(later, start, "seed {seed}: the CDFs adapt");
    }
}

#[test]
fn a_list_in_parts_codes_as_one() {
    // A tile's rows are lists of their own, coded one after another.
    let (start, starts) = tables(&mut Lcg(5));
    let mut places: Vec<u16> = (0..start.len() as u16).collect();
    let mut whole = Tokens::default();
    let mut parts = [Tokens::default(), Tokens::default(), Tokens::default()];
    for (seed, part) in parts.iter_mut().enumerate() {
        give(&mut whole, &mut places, &starts, seed as u64, 700);
        give(part, &mut places, &starts, seed as u64, 700);
    }
    let code = |lists: &[Tokens]| {
        let mut cdfs = start.clone();
        let mut w = SymbolWriter::new(true, usize::MAX);
        for list in lists {
            w.replay(list, &mut cdfs);
        }
        (w.finish().unwrap(), cdfs)
    };
    assert_eq!(code(&parts), code(&[whole]));
}

#[test]
fn bits_take_a_token_for_every_sixteen() {
    for (bits, tokens) in [(0, 0), (1, 1), (16, 1), (17, 2), (32, 2)] {
        let mut list = Tokens::default();
        list.literal(bits, 0xdead_beef);
        assert_eq!(list.len(), tokens, "{bits} bits");
        // And they code as the bits themselves.
        let (mut later, mut at_once) = (
            SymbolWriter::new(true, usize::MAX),
            SymbolWriter::new(true, usize::MAX),
        );
        later.replay(&list, &mut []);
        at_once.literal(bits, 0xdead_beef);
        assert_eq!(later.finish(), at_once.finish(), "{bits} bits");
    }
    let mut list = Tokens::default();
    list.bool(true);
    assert_eq!(list.len(), 1);
}

#[test]
fn a_symbol_whose_cdf_is_missing_spoils_the_tile() {
    let (start, starts) = tables(&mut Lcg(9));
    let mut places: Vec<u16> = (0..start.len() as u16).collect();
    // The last CDF of 3 entries, of 11 (a split at the edge too) and of 17.
    for (len, edge) in [(3, false), (11, false), (11, true), (17, false)] {
        let &(at, _) = starts.iter().rfind(|s| s.1 == len).unwrap();
        let mut list = Tokens::default();
        if edge {
            list.edge_split(&places[at..at + len], true);
        } else {
            list.symbol(1, &mut places[at..at + len]);
        }
        let code = |cdfs: &[u16]| {
            let mut w = SymbolWriter::new(true, usize::MAX);
            w.replay(&list, &mut cdfs.to_vec());
            w.finish()
        };
        assert!(code(&start).is_some());
        assert!(
            code(&start[..at + len - 1]).is_none(),
            "{len} entries, cut short"
        );
    }
}
