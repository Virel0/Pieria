//! Reads any bytes as an Ogg file of Opus streams on one thread and on two to four, through
//! `pieria_opus::ogg::each_block`, and as a transport stream's run of Opus access units. Nothing
//! panics; every thread count hands out the same blocks, bit for bit, and says the same of what
//! it did; the samples handed out add up to what it says; and every access unit lies within the
//! data.

#![no_main]

use std::ops::ControlFlow;

use libfuzzer_sys::fuzz_target;
use pieria_core::{Error, Limits, Threads};
use pieria_opus::ogg::{Decoded, each_block};
use pieria_opus::ts::AccessUnit;

/// Every block's channels and samples as bits, and how decoding ended.
type Seen = (Vec<(u8, Vec<u32>)>, Result<Decoded, Error>);

fn decode(data: &[u8], limits: &Limits, threads: usize) -> Seen {
    let mut blocks = Vec::new();
    let mut counted = 0u64;
    let ended = each_block(data, limits, Threads::new(threads), |b, config| {
        assert_eq!(usize::from(b.channels), usize::from(config.channels));
        assert_eq!(b.samples.len(), usize::from(b.channels) * b.len);
        counted += b.len as u64;
        blocks.push((b.channels, b.samples.iter().map(|s| s.to_bits()).collect()));
        Ok(ControlFlow::Continue(()))
    });
    if let Ok(done) = &ended {
        assert_eq!(done.samples, counted);
    }
    (blocks, ended)
}

fuzz_target!(|data: &[u8]| {
    let limits = Limits {
        max_allocation: 1 << 22,
        max_elements: 1 << 14,
        ..Limits::default()
    };
    let one = decode(data, &limits, 1);
    let threads = 2 + usize::from(data.first().copied().unwrap_or(0) % 3);
    assert_eq!(one, decode(data, &limits, threads));
    let mut at = 0;
    while let Some(rest) = data.get(at..).filter(|r| !r.is_empty()) {
        match AccessUnit::parse(rest) {
            Ok(unit) => {
                assert!(unit.packet.start <= unit.packet.end && unit.len() <= rest.len());
                at += unit.len();
            }
            Err(Error::Truncated { .. }) => break,
            Err(_) => at += 1,
        }
    }
});
