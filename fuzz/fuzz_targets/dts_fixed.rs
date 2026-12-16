//! Decodes any bytes as DTS core frames in fixed point one after another, a byte on after each
//! error, so that each frame runs on the filter, LFE and ADPCM history of the one before; where
//! a frame holds lossless data, its core is handed to the lossless decoder, and the fixed-point
//! decoder is told where that fails. Nothing panics, and
//! every frame holds whole 24-bit channels of the core's samples for the speakers it names, or
//! twice them for a 48 kHz core under lossless audio at 96 kHz: the core's, and those its XCH or
//! XXCH sets add.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_dts::{Core, FixedDecoder, FixedFrame, Lossless, lossless_data};
use pieria_headers::dts::DtsCore;

/// Checks what every frame promises, `core` its core frame's header.
fn check(frame: &FixedFrame, core: &DtsCore) {
    let channels = frame.speakers.count_ones() as usize;
    // Five primary channels and LFE, then XCH's one or up to four XXCH sets of two.
    assert!((1..=14).contains(&channels));
    // The core's samples, or twice them for a 48 kHz core under lossless audio at 96 kHz.
    let samples = core.samples as usize;
    let wide = core.sample_rate == 48_000 && frame.len == 2 * samples;
    assert!(frame.len == samples || wide);
    assert!((6 * 32..=128 * 32).contains(&samples));
    assert_eq!(frame.samples.len(), channels * frame.len);
    let limit = 1i32 << 23;
    assert!(frame.samples.iter().all(|s| (-limit..limit).contains(s)));
}

fuzz_target!(|data: &[u8]| {
    let mut fixed = FixedDecoder::default();
    let mut lossless = Lossless::default();
    let mut at = 0;
    for _ in 0..64 {
        let Some(rest) = data.get(at..).filter(|r| !r.is_empty()) else {
            break;
        };
        let Ok(frame) = fixed.decode(rest) else {
            at += 1;
            continue;
        };
        // A frame the decoder took has a core header it read.
        let header = pieria_headers::dts::parse_core(rest);
        assert!(header.is_ok());
        let Ok(header) = header else {
            return;
        };
        check(&frame, &header);
        let core = Core {
            mask: frame.speakers,
            len: frame.len,
            samples: frame.samples,
        };
        // Lossless audio over the core that doesn't decode is said to be lost, as a host says it.
        match lossless_data(rest)
            .map(|found| found.map(|f| lossless.decode(f.xll, true, Some(core))))
        {
            Ok(Some(Ok(decoded))) => {
                let audio = decoded.audio;
                assert_eq!(audio.samples.len(), usize::from(audio.channels) * audio.len);
            }
            Ok(None) => {}
            Ok(Some(Err(_))) | Err(_) => fixed.lost(),
        }
        at += header.size.max(1);
    }
});
