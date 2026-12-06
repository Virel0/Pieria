//! Decodes any bytes as MPEG audio frames of any layer one after another, a byte on after each
//! error, as a raw stream gives them, with one decoder throughout so that later frames reach
//! into the bit reservoir and overlap the earlier ones leave, and layers follow each other
//! through one filter bank. Nothing panics, a frame that decodes takes some of the data and no
//! more, and every frame holds 384, 576 or 1152 finite samples for each of its one or two
//! channels.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_mp3::Decoder;

fuzz_target!(|data: &[u8]| {
    let mut decoder = Decoder::new();
    let mut at = 0;
    for _ in 0..256 {
        let Some(rest) = data.get(at..).filter(|r| r.len() >= 4) else {
            break;
        };
        match decoder.decode(rest) {
            Ok((block, used)) => {
                assert!(used > 0 && used <= rest.len());
                assert!(matches!(block.len, 384 | 576 | 1152));
                assert!((1..=2).contains(&block.channels));
                assert_eq!(block.samples.len(), block.len * usize::from(block.channels));
                // Values reach at most 8206^(4/3) 2^(45/4), a little over 3.9e8, before the
                // transforms; their sums stay far below this.
                assert!(block.samples.iter().all(|s| s.is_finite() && s.abs() < 1e15));
                at += used;
            }
            Err(_) => at += 1,
        }
    }
});
