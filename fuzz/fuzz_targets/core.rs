//! Time rescaling and reading from a byte slice, directly and through a buffered window, with
//! every value taken from the input: nothing panics, a time base rescaled to itself is
//! unchanged, an exact read succeeds exactly when the slice holds the bytes asked for, and a
//! buffered read gives the same bytes as a direct one.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::{Buffered, Error, Source, TimeBase, read_exact_at};

fn u32_at(input: &[u8], at: usize) -> u32 {
    let mut bytes = [0; 4];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = input.get(at + i).copied().unwrap_or(0);
    }
    u32::from_le_bytes(bytes)
}

fuzz_target!(|input: &[u8]| {
    let ticks = i64::from(u32_at(input, 0)) << 32 | i64::from(u32_at(input, 4));
    if let (Some(from), Some(to)) = (
        TimeBase::new(u32_at(input, 8), u32_at(input, 12)),
        TimeBase::new(u32_at(input, 16), u32_at(input, 20)),
    ) {
        let _ = from.rescale(ticks, to);
        assert_eq!(from.rescale(ticks, from), Some(ticks));
    }

    let data = input.get(24..).unwrap_or(&[]);
    let offset = u64::from(u32_at(input, 0) % 4096);
    let mut buf = vec![0; (u32_at(input, 4) % 4096) as usize];
    let fits = offset + buf.len() as u64 <= data.len() as u64;
    match read_exact_at(data, offset, &mut buf) {
        Ok(()) => assert!(fits || buf.is_empty()),
        Err(Error::Truncated { at }) => {
            assert!(!fits && at <= data.len().max(offset as usize) as u64)
        }
        Err(e) => panic!("a byte slice can only run out: {e}"),
    }

    let buffered = Buffered::new(data);
    for i in 0..8 {
        let at = u64::from(u32_at(input, 24 + 4 * i) % 200_000);
        let mut direct = vec![0; (i * 37) % 300];
        let mut through = direct.clone();
        let n = data.read_at(at, &mut direct).unwrap();
        let m = buffered.read_at(at, &mut through).unwrap();
        assert_eq!(direct[..n], through[..m]);
    }
});
