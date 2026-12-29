//! Reads any bytes as a Musepack file, and again from the sample the last bytes say. Nothing
//! panics, every piece holds its channels' samples, no more of them come than the headers say, and
//! every one is a number. A few bytes can stand for hours of silence, so decoding stops after
//! a million samples.

#![no_main]

use std::ops::ControlFlow;

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_mpc::{File, each_block, end, read};

/// Samples of a channel decoded before stopping.
const ENOUGH: u64 = 1 << 20;

/// Decodes from `from` on, and counts a channel's samples.
fn decode(data: &[u8], file: &File, from: u64) -> u64 {
    let mut all = 0;
    let _ = each_block(data, file, &Limits::default(), from, |b| {
        assert!(matches!(b.channels, 1 | 2) && b.len > 0);
        assert_eq!(b.samples.len(), b.len * usize::from(b.channels));
        assert!(b.samples.iter().all(|s| s.is_finite()));
        all += b.len as u64;
        Ok(match all < ENOUGH {
            true => ControlFlow::Continue(()),
            false => ControlFlow::Break(()),
        })
    });
    all
}

fuzz_target!(|data: &[u8]| {
    let Ok(file) = read(data, &Limits::default()) else {
        return;
    };
    let total = file.info.samples.unwrap_or(u64::MAX);
    // In version 7 the last frame has its own word for how many of its samples count.
    let most = total.saturating_add(if file.info.version == 7 { 1151 } else { 0 });
    assert!(decode(data, &file, 0) <= most);
    if let Ok(Some(end)) = end(data, &file) {
        assert!(end <= data.len() as u64);
    }
    if let Some(&last) = data.last_chunk::<4>()
        && total > 0
    {
        let from = u64::from(u32::from_le_bytes(last)) % total;
        assert!(decode(data, &file, from) <= most - from);
    }
});
