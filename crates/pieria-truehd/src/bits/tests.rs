#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use super::*;

/// Bit `at` of `data`, most significant first, 0 past the end.
fn bit_at(data: &[u8], at: u64) -> u64 {
    let byte = data
        .get(usize::try_from(at / 8).unwrap())
        .copied()
        .unwrap_or(0);
    u64::from((byte >> (7 - at % 8)) & 1)
}

#[test]
fn reads_as_a_bit_at_a_time_from_any_position_to_the_end() {
    let data: Vec<u8> = (0..64u8).map(|i| i.wrapping_mul(97) ^ 0xA5).collect();
    let len = data.len() as u64 * 8;
    // Every width from none to the most a read may take, in a mixed order.
    let widths = MAX_READ as u64 + 1;
    let steps: Vec<u32> = (0..widths).map(|k| (k * 23 % widths) as u32).collect();
    assert!(steps.contains(&MAX_READ) && steps.contains(&0));
    for start in 0..=len {
        let mut bits = Bits::new(&data, start);
        let mut at = start;
        for (i, &n) in steps
            .iter()
            .cycle()
            .skip(start as usize)
            .take(80)
            .enumerate()
        {
            assert_eq!(bits.position(), at);
            let window = bits.window();
            let expected =
                (0..u64::from(MAX_READ)).fold(0u64, |w, k| (w << 1) | bit_at(&data, at + k));
            assert_eq!(
                window >> (64 - MAX_READ),
                expected,
                "from {start}, step {i}, at {at}"
            );
            if at + u64::from(n) > len {
                assert!(matches!(bits.consume(n), Err(Error::Truncated { .. })));
                // A failed step leaves the reader where it was.
                assert_eq!(bits.position(), at);
                break;
            }
            bits.consume(n).unwrap();
            at += u64::from(n);
        }
    }
}

#[test]
fn reads_single_bits_up_to_the_end() {
    let data = [0b1011_0010, 0b0111_1110];
    let mut bits = Bits::new(&data, 3);
    let read: Vec<u32> = (0..13).map(|_| bits.bit().unwrap()).collect();
    assert_eq!(read, [1, 0, 0, 1, 0, 0, 1, 1, 1, 1, 1, 1, 0]);
    assert!(bits.bit().is_err());
    assert_eq!(bits.position(), 16);
}
