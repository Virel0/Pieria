use super::*;
use crate::testing::{Writer, packed_float};

fn book(header: &Writer) -> Result<Codebook, Error> {
    Codebook::read(&mut Bits::new(&header.bytes), &Limits::default())
}

/// The entries `codewords` decode to, each given as (length, codeword).
fn decode(book: &Codebook, codewords: &[(u32, u32)]) -> Vec<Option<u32>> {
    let mut w = Writer::default();
    for &(len, code) in codewords {
        w.code(len, code);
    }
    let mut b = Bits::new(&w.bytes);
    codewords.iter().map(|_| book.entry(&mut b)).collect()
}

#[test]
fn assigns_codewords_as_the_specifications_example_does() {
    // Vorbis I, 3.2.1: lengths 2, 4, 4, 4, 4, 2, 3, 3 give 00, 0100, 0101, 0110, 0111, 10,
    // 110 and 111.
    let mut w = Writer::default();
    w.codebook(1, &[2, 4, 4, 4, 4, 2, 3, 3]).put(4, 0);
    let b = book(&w).unwrap();
    let codes = [
        (2, 0b00),
        (4, 0b0100),
        (4, 0b0101),
        (4, 0b0110),
        (4, 0b0111),
        (2, 0b10),
    ];
    let codes = [&codes[..], &[(3, 0b110), (3, 0b111)]].concat();
    let want: Vec<_> = (0..8).map(Some).collect();
    assert_eq!(decode(&b, &codes), want);
    // Backwards, so each sits at another alignment.
    let reversed: Vec<_> = codes.iter().rev().copied().collect();
    assert_eq!(
        decode(&b, &reversed),
        want.into_iter().rev().collect::<Vec<_>>()
    );
}

#[test]
fn decodes_codewords_longer_than_the_first_lookup() {
    // Lengths 1, 2, ..., 14, 14: a codeword of n ones then a zero for each entry.
    let lengths: Vec<u32> = (1..=14).chain([14]).collect();
    let mut w = Writer::default();
    w.codebook(1, &lengths).put(4, 0);
    let b = book(&w).unwrap();
    let codes: Vec<(u32, u32)> = lengths
        .iter()
        .enumerate()
        .map(|(e, &l)| {
            (
                l,
                if e == 14 {
                    (1 << 14) - 1
                } else {
                    ((1 << l) - 1) ^ 1
                },
            )
        })
        .collect();
    let got = decode(&b, &codes);
    assert_eq!(got, (0..15).map(Some).collect::<Vec<_>>());
}

#[test]
fn skips_unused_entries() {
    let mut w = Writer::default();
    w.codebook(1, &[0, 1, 0, 2, 2]).put(4, 0);
    let b = book(&w).unwrap();
    assert_eq!(
        decode(&b, &[(2, 0b11), (1, 0), (2, 0b10)]),
        [Some(4), Some(1), Some(3)]
    );
}

#[test]
fn a_single_codeword_takes_one_bit_either_way() {
    let mut w = Writer::default();
    w.codebook(1, &[0, 0, 1]).put(4, 0);
    let b = book(&w).unwrap();
    assert_eq!(decode(&b, &[(1, 0), (1, 1)]), [Some(2), Some(2)]);
    let mut w = Writer::default();
    w.codebook(1, &[0, 2]).put(4, 0);
    assert!(book(&w).is_err(), "a single codeword must have length 1");
}

#[test]
fn refuses_trees_with_too_many_or_too_few_codewords() {
    for lengths in [&[1, 1, 1][..], &[2, 2, 2], &[1, 2], &[3, 3, 2, 2, 2, 2]] {
        let mut w = Writer::default();
        w.codebook(1, lengths).put(4, 0);
        assert!(book(&w).is_err(), "{lengths:?}");
    }
}

#[test]
fn reads_lengths_in_runs() {
    // Ordered, from length 1: one entry of length 1, one of 2, two of 3, giving 0, 10, 110 and
    // 111. Each run takes ilog(entries left) bits.
    let mut w = Writer::default();
    w.put(24, 0x56_4342)
        .put(16, 1)
        .put(24, 4)
        .put(1, 1)
        .put(5, 0);
    w.put(ilog(4), 1).put(ilog(3), 1).put(ilog(2), 2).put(4, 0);
    let b = book(&w).unwrap();
    assert_eq!(
        decode(&b, &[(1, 0), (2, 0b10), (3, 0b110), (3, 0b111)]),
        [Some(0), Some(1), Some(2), Some(3)]
    );
    // A run past the entries is refused.
    let mut w = Writer::default();
    w.put(24, 0x56_4342)
        .put(16, 1)
        .put(24, 4)
        .put(1, 1)
        .put(5, 0)
        .put(3, 5);
    assert!(book(&w).is_err());
}

#[test]
fn unpacks_floats() {
    assert_eq!(float32_unpack(packed_float(1 << 20, -20) as u32), 1.0);
    assert_eq!(float32_unpack(packed_float(-(1 << 20), -21) as u32), -0.5);
    assert_eq!(float32_unpack(packed_float(3, 0) as u32), 3.0);
    assert_eq!(float32_unpack(0), 0.0);
}

#[test]
fn lookup1_values_is_the_largest_root() {
    let cases = [
        (4096, 2, 64),
        (4097, 2, 64),
        (4095, 2, 63),
        (8, 3, 2),
        (7, 3, 1),
        (1, 8, 1),
    ];
    for (entries, dims, want) in cases {
        assert_eq!(lookup1_values(entries, dims), want, "{entries} {dims}");
    }
    assert_eq!(lookup1_values((1 << 24) - 1, 1), (1 << 24) - 1);
    assert_eq!(lookup1_values(1 << 24, 24), 2);
}

/// A book of `entries` entries of length 2 (4 entries) and `dims` dimensions, with lookup
/// `kind`, minimum -1, delta 0.5, 3-bit `multiplicands`.
fn lattice(kind: u64, dims: u32, sequence: bool, multiplicands: &[u64]) -> Codebook {
    let mut w = Writer::default();
    w.codebook(dims, &[2, 2, 2, 2]);
    w.put(4, kind)
        .put(32, packed_float(-1, 0))
        .put(32, packed_float(1, -1));
    w.put(4, 2).put(1, u64::from(sequence));
    for &m in multiplicands {
        w.put(3, m);
    }
    book(&w).unwrap()
}

#[test]
fn builds_vectors_from_a_lattice() {
    // Type 1, 2 dimensions over 4 entries: 2 values per dimension, entry e takes value
    // e % 2 then e / 2. Values are m × 0.5 − 1: 0 gives −1, 3 gives 0.5.
    let b = lattice(1, 2, false, &[0, 3]);
    assert_eq!(b.vector(0), [-1.0, -1.0]);
    assert_eq!(b.vector(1), [0.5, -1.0]);
    assert_eq!(b.vector(2), [-1.0, 0.5]);
    assert_eq!(b.vector(3), [0.5, 0.5]);
    // With sequence_p, each value adds the one before.
    let b = lattice(1, 2, true, &[0, 3]);
    assert_eq!(b.vector(1), [0.5, -0.5]);
}

#[test]
fn builds_vectors_from_a_list() {
    // Type 2: each entry's own multiplicands.
    let b = lattice(2, 2, false, &[0, 1, 2, 3, 4, 5, 6, 7]);
    assert_eq!(b.vector(0), [-1.0, -0.5]);
    assert_eq!(b.vector(3), [2.0, 2.5]);
    let b = lattice(2, 2, true, &[0, 1, 2, 3, 4, 5, 6, 7]);
    assert_eq!(b.vector(3), [2.0, 4.5]);
}

#[test]
fn refuses_what_a_codebook_cant_be() {
    let mut w = Writer::default();
    w.put(24, 0x56_4343);
    assert!(book(&w).is_err(), "a wrong sync pattern");
    let mut w = Writer::default();
    w.codebook(0, &[1, 1]).put(4, 0);
    assert!(book(&w).is_err(), "no dimensions");
    let mut w = Writer::default();
    w.codebook(1, &[1, 1]).put(4, 3);
    assert!(book(&w).is_err(), "lookup type 3");
    let mut w = Writer::default();
    w.codebook(1, &[1, 1])
        .put(4, 1)
        .put(32, 0)
        .put(32, 0)
        .put(4, 15)
        .put(1, 0);
    assert!(
        matches!(book(&w), Err(Error::Truncated { .. })),
        "multiplicands missing"
    );
}
