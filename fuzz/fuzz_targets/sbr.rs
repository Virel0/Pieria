//! Reads any bytes as HE-AAC's SBR data: the first byte picks the core sample rate and whether
//! the data follows a channel pair, and the rest is cut into fill elements' bytes by a length
//! byte each, read one after another with the setup of the last header read. Nothing panics,
//! and a payload read never ends past its element.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_aac::sbr::{self, MAX_FILL};

fuzz_target!(|data: &[u8]| {
    let Some((&pick, mut data)) = data.split_first() else {
        return;
    };
    let rate = usize::from(pick & 0x0f) % 12;
    let pair = pick & 0x10 != 0;
    let mut setup = None;
    for _ in 0..64 {
        let Some((&len, rest)) = data.split_first() else {
            return;
        };
        let len = usize::from(len).min(rest.len()).min(MAX_FILL);
        let (payload, rest) = rest.split_at(len);
        data = rest;
        if let Ok(p) = sbr::read(payload, pair, rate, setup.as_ref()) {
            assert!(p.left <= 8 * payload.len());
            assert_eq!(p.count, if pair { 2 } else { 1 });
            if p.setup.is_some() {
                setup = p.setup;
            }
        }
    }
});
