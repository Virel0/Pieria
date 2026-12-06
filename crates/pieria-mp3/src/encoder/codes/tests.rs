use super::*;
use crate::bits::Bits;
use crate::huffman::{books as decoding, pair, quad};

/// A run of `n` values up to `most`, from a fixed sequence.
fn values(n: usize, most: u32, seed: u32) -> Vec<i32> {
    let mut x = seed.wrapping_mul(2_654_435_761).max(1);
    (0..n)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            let m = (x >> 8) % (most + 1);
            // Mostly small values, as music gives.
            let m = if x & 3 == 0 { m } else { m.min(2) };
            if x & 16 == 0 { m as i32 } else { -(m as i32) }
        })
        .collect()
}

#[test]
fn every_pair_table_writes_what_the_decoder_reads() {
    let b = books();
    for table in 0u8..32 {
        let Some(book) = b.pair(table) else { continue };
        let v = values(64, book.most, u32::from(table) + 1);
        let mut w = Writer::default();
        b.write(&mut w, &v, table);
        assert_eq!(Some(w.len() as u32), b.count(&v, table), "table {table}");
        let bytes = w.finish();
        let mut r = Bits::new(&bytes, 0);
        let (dec, linbits) = decoding().pairs[usize::from(table)].as_ref().unwrap();
        let mut out = vec![0i32; 64];
        for slot in out.chunks_mut(2) {
            pair(&mut r, dec, *linbits, slot);
        }
        assert_eq!(out, v, "table {table}");
    }
}

#[test]
fn both_count1_tables_write_what_the_decoder_reads() {
    let b = books();
    let v: Vec<i32> = values(64, 1, 7);
    let counts = b.count_quads(&v);
    for (table, count) in [false, true].into_iter().zip(counts) {
        let mut w = Writer::default();
        b.write_quads(&mut w, &v, table);
        assert_eq!(w.len() as u32, count);
        let bytes = w.finish();
        let mut r = Bits::new(&bytes, 0);
        let mut out = vec![0i32; 64];
        for slot in out.chunks_mut(4) {
            quad(&mut r, &decoding().quads[usize::from(table)], slot);
        }
        assert_eq!(out, v);
    }
}

#[test]
fn the_chosen_table_is_the_cheapest_that_holds_the_values() {
    let b = books();
    for most in [1u32, 2, 3, 5, 7, 15, 16, 30, 200, MOST] {
        let v = values(40, most, most);
        let top = v.iter().map(|x| x.unsigned_abs()).max().unwrap();
        let pairs = Pairs::new(&v);
        let (table, bits) = b.choose(&pairs, 0, 20, top);
        assert_eq!(b.count(&v, table), Some(bits));
        // No table at all is cheaper by more than the next groups could be.
        assert!(b.pair(table).unwrap().most >= top);
    }
    assert_eq!(b.choose(&Pairs::new(&[0, 0, 0, 0]), 0, 2, 0), (0, 0));
    // The counts from keys agree with counting the values.
    let v = values(64, 300, 9);
    let pairs = Pairs::new(&v);
    for table in 1u8..32 {
        let top = v.iter().map(|x| x.unsigned_abs()).max().unwrap();
        assert_eq!(
            b.cost(&pairs, 0, 32, top, table),
            b.count(&v, table),
            "{table}"
        );
    }
    assert_eq!(b.count(&[16, 0], 15), None);
}
