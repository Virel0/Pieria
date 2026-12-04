//! Drives a bit reader with a script of reads taken from the input itself: whatever the bytes
//! and whatever is asked of them, nothing panics and the reader never claims a position past
//! the data.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_bits::BitReader;

fuzz_target!(|input: &[u8]| {
    // The first byte says how many script bytes follow; the rest is the data to read.
    let Some((&count, rest)) = input.split_first() else {
        return;
    };
    let (script, data) = rest.split_at(usize::from(count % 32).min(rest.len()));
    let total = data.len() as u64 * 8;
    let mut r = BitReader::new(data);
    for &op in script {
        let arg = u32::from(op >> 3);
        let _ = match op & 7 {
            0 => r.read_bit().map(u64::from),
            1 => r.read_bits(arg * 3 % 70),
            2 => r.peek_bits(arg * 3 % 70),
            3 => r.skip_bits(u64::from(arg) * 5).map(|()| 0),
            4 => r.read_ue(),
            5 => r.read_se().map(|v| v as u64),
            _ => {
                r.align_to_byte();
                Ok(0)
            }
        };
        assert!(r.position() <= total);
        assert_eq!(r.position() + r.bits_left(), total);
    }
});
