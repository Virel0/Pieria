use super::*;
use crate::bits::Bits;

/// Codes `residual` after `order` warm-up samples as `choose` decides, and reads it back the
/// way the decoder does, checking the bits `choose` promised are about right: a third of a
/// bit per residual, as it guesses at their low bits.
fn round_trip(residual: &[i32], order: usize, max_order: u32) -> Partitions {
    let mut parts = Partitions::default();
    let promised = choose(residual, order, max_order, &mut parts);
    let mut w = BitWriter::default();
    write(&mut w, residual, order, &parts);
    w.align();
    let bytes = w.bytes().to_vec();
    let actual = bytes.len() as u64 * 8;
    assert!(
        actual.abs_diff(promised) < residual.len() as u64 / 3 + 64,
        "{actual} {promised}"
    );
    let mut r = Bits::new(&bytes);
    let method = r.read(2).unwrap();
    let (parameter_bits, escape) = if method == 0 { (4, 15) } else { (5, 31) };
    let partition_order = r.read(4).unwrap() as u32;
    assert_eq!(partition_order, parts.order);
    let per = residual.len() >> partition_order;
    let mut back = residual[..order].to_vec();
    for p in 0..1usize << partition_order {
        let count = if p == 0 { per - order } else { per };
        let k = r.read(parameter_bits).unwrap() as u32;
        let mut part = vec![0i32; count];
        if k == escape {
            let size = r.read(5).unwrap() as u32;
            for x in &mut part {
                *x = r.read_signed(size).unwrap() as i32;
            }
        } else {
            r.read_rice(k, &mut part, |v| v as i32).unwrap();
        }
        back.extend(part);
    }
    assert_eq!(back, residual);
    parts
}

fn noise(n: usize, size: i32, seed: u32) -> Vec<i32> {
    let mut s = seed;
    (0..n)
        .map(|_| {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            ((u64::from(s) % (2 * size as u64 + 1)) as i64 - i64::from(size)) as i32
        })
        .collect()
}

#[test]
fn residuals_of_every_size_read_back() {
    for size in [0, 1, 7, 300, 40_000, 1 << 20, i32::MAX] {
        for order in [0, 2, 12, 32] {
            let residual = noise(4096, size, 7);
            round_trip(&residual, order, MAX_ORDER);
        }
    }
}

#[test]
fn quiet_and_loud_stretches_get_partitions_of_their_own() {
    let mut residual = noise(4096, 3, 1);
    residual[2048..].copy_from_slice(&noise(2048, 30_000, 2));
    let parts = round_trip(&residual, 8, 6);
    assert!(parts.order >= 1);
    let quiet = parts.codes[0];
    let loud = parts.codes[(1 << parts.order) - 1];
    assert!(quiet < loud, "{quiet} {loud}");
}

#[test]
fn partitions_divide_the_block_and_outlast_the_warm_up() {
    // 4095 is odd: one partition only.
    assert_eq!(round_trip(&noise(4095, 100, 3), 4, 8).order, 0);
    // 4096 samples and order 32: partitions of 32 would leave the first empty, so 64 at least.
    let parts = round_trip(&noise(4096, 2, 4), 32, 8);
    assert!(4096 >> parts.order > 32);
    assert_eq!(top_order(4096, 32, 8), 6);
    assert_eq!(top_order(4096, 0, 8), 8);
    assert_eq!(top_order(192, 0, 15), 6);
}

#[test]
fn large_residuals_take_five_bit_parameters_and_silence_an_escape() {
    // Mostly around 2^18, with a few near 2^26 that would make escaped numbers wide.
    let mut residual = noise(1024, 1 << 18, 5);
    for x in residual.iter_mut().step_by(100) {
        *x = 1 << 26;
    }
    let parts = round_trip(&residual, 0, 0);
    assert_eq!(parts.method, 1);
    assert!((15..=30).contains(&parts.codes[0]), "{}", parts.codes[0]);
    let parts = round_trip(&vec![0; 1024], 0, 0);
    assert_eq!(parts.codes[0], ESCAPED);
}

#[test]
fn the_quick_look_is_close_to_the_full_search() {
    let residual = noise(4096, 500, 9);
    let mut parts = Partitions::default();
    let full = choose(&residual, 2, 6, &mut parts);
    let quick = quick(&residual, 2, 6);
    assert!(quick.abs_diff(full) < 200, "{quick} {full}");
}
