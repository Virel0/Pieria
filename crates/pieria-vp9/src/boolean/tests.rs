use super::*;
use crate::craft::bits::BoolEncoder;
use crate::craft::chooser::Rng;

/// Bits and their probabilities, as many as wanted.
fn symbols(seed: u64, n: usize) -> Vec<(bool, u8)> {
    let mut rng = Rng(seed);
    (0..n)
        .map(|_| {
            let p = 1 + rng.below(255) as u8;
            (rng.below(256) >= u32::from(p), p)
        })
        .collect()
}

#[test]
fn what_the_encoder_codes_is_read_back() {
    for seed in 1..40 {
        let symbols = symbols(seed, 3 + (seed as usize * 37) % 900);
        let mut encoder = BoolEncoder::default();
        for &(bit, p) in &symbols {
            encoder.put(bit, p);
        }
        let bytes = encoder.finish();
        let mut decoder = BoolDecoder::new(&bytes).unwrap();
        for (i, &(bit, p)) in symbols.iter().enumerate() {
            assert_eq!(decoder.read(p), bit, "seed {seed}, symbol {i}");
        }
        assert!(!decoder.overrun(), "seed {seed}");
        assert!(bytes.last().unwrap() & 0xE0 != 0xC0);
    }
}

#[test]
fn reading_past_the_end_is_noticed_and_reads_zeros() {
    let symbols = symbols(7, 400);
    let mut encoder = BoolEncoder::default();
    for &(bit, p) in &symbols {
        encoder.put(bit, p);
    }
    let bytes = encoder.finish();
    let cut = &bytes[..bytes.len() / 2];
    // The same data with zeros after it reads the same, and doesn't run out.
    let mut padded = cut.to_vec();
    padded.resize(bytes.len() + 64, 0);
    let mut short = BoolDecoder::new(cut).unwrap();
    let mut long = BoolDecoder::new(&padded).unwrap();
    for (i, &(_, p)) in symbols.iter().enumerate() {
        assert_eq!(short.read(p), long.read(p), "symbol {i}");
    }
    assert!(short.overrun());
    assert!(!long.overrun());
}

#[test]
fn an_empty_part_or_a_marker_bit_set_is_refused() {
    assert!(BoolDecoder::new(&[]).is_err());
    assert!(BoolDecoder::new(&[0x80, 0]).is_err());
    assert!(BoolDecoder::new(&[0x7F]).is_ok());
}

#[test]
fn a_tree_gives_each_leaf() {
    // The intra mode tree read with bits coded at an even chance: the leaves in tree order.
    let tree = crate::trees::INTRA_MODE;
    let paths: [(&[bool], u8); 4] = [
        (&[false], 0),
        (&[true, false], 9),
        (&[true, true, false], 1),
        (&[true, true, true, true, true, true, true], 7),
    ];
    for (path, leaf) in paths {
        let mut encoder = BoolEncoder::default();
        path.iter().for_each(|&bit| encoder.put(bit, 128));
        let bytes = encoder.finish();
        let mut decoder = BoolDecoder::new(&bytes).unwrap();
        assert_eq!(decoder.tree(&tree, &[128; 9]), leaf);
    }
}
