//! Reads any bytes as HE-AAC's SBR data: the first byte picks the core sample rate and whether
//! the data follows a channel pair, and the rest is cut into fill elements' bytes by two
//! length bytes each, up to the most a fill element holds. They are read one after another,
//! the setup carried from each to the next as the decoder carries it: a header read replaces
//! it and a refused payload clears it. Nothing panics, and what a payload holds stays within
//! the limits the reader enforces.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_aac::sbr::{self, MAX_ENVELOPES, MAX_FILL, Payload};

fuzz_target!(|data: &[u8]| {
    let Some((&pick, mut data)) = data.split_first() else {
        return;
    };
    let rate = usize::from(pick & 0x0f) % 12;
    let pair = pick & 0x10 != 0;
    let mut setup = None;
    for _ in 0..64 {
        let Some((&[low, high], rest)) = data.split_first_chunk::<2>() else {
            return;
        };
        let len = usize::from(u16::from_le_bytes([low, high])) % (MAX_FILL + 1);
        let len = len.min(rest.len());
        let (payload, rest) = rest.split_at(len);
        data = rest;
        let before = setup;
        match sbr::read(payload, pair, rate, &mut setup) {
            Ok(p) => {
                assert_eq!(p.count, if pair { 2 } else { 1 });
                assert_eq!(setup, p.setup.or(before));
                check(&p);
            }
            Err(_) => {
                // Only a fill element of another extension type leaves the setup alone.
                let kind = payload.first().map(|b| b >> 4);
                if kind.is_some_and(|k| sbr::EXTENSIONS.contains(&k)) {
                    assert_eq!(setup, None);
                } else {
                    assert_eq!(setup, before);
                }
            }
        }
    }
});

/// What every payload read holds: grids of 1 to `MAX_ENVELOPES` envelopes, one grid and one set
/// of inverse filtering modes in a coupled pair, and raw noise floors ffmpeg takes: 0 to 30,
/// or 0 to 15 for a coupled pair's balances.
fn check(p: &Payload) {
    for (i, c) in p.channels.iter().take(p.count).enumerate() {
        assert!((1..=MAX_ENVELOPES).contains(&c.grid.envelopes));
        assert!(c.grid.class <= 3);
        let largest = if p.coupled && i == 1 { 15 } else { 30 };
        for (time, noise) in c.noise_time.iter().zip(&c.noise) {
            if !time {
                assert!((0..=largest).contains(&noise[0]), "{}", noise[0]);
            }
        }
    }
    let [first, second] = &p.channels;
    if p.coupled {
        assert_eq!(first.grid, second.grid);
        assert_eq!(first.inverse_filtering, second.inverse_filtering);
    }
}
