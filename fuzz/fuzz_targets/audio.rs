//! Any bytes as a file, through what `pieria loudness` runs: `pieria-audio` picks and decodes
//! its first audio stream, and `pieria-loudness` measures it. Nothing panics; every block's
//! speakers match its channels; the samples handed out add up to what the decoder says; and
//! whatever is measured is a finite number, the true peak never below the sample peak. Decoded
//! again from a time the first byte gives, as `pieria pcm` does, with Matroska's cues and MP4's
//! sample tables to seek by, the same holds.

#![no_main]

use std::ops::ControlFlow;

use libfuzzer_sys::fuzz_target;
use pieria_audio::Audio;
use pieria_core::Limits;

fuzz_target!(|data: &[u8]| {
    let limits = Limits {
        max_allocation: 1 << 22,
        max_elements: 1 << 14,
        ..Limits::default()
    };
    let mut counted = 0u64;
    let decoded = pieria_audio::each_block(data, None, &limits, |audio, speakers| {
        let (channels, len) = match audio {
            Audio::Int(b) => (b.channels, b.len),
            Audio::Float(b) => (b.channels, b.len),
        };
        assert_eq!(speakers.len(), usize::from(channels));
        counted += len as u64;
        Ok(ControlFlow::Continue(()))
    });
    if let Ok(decoded) = decoded {
        assert_eq!(decoded.samples, counted);
    }
    let from_ns = data.first().map_or(0, |&b| u64::from(b) * 40_000_000);
    let mut counted = 0u64;
    let decoded = pieria_audio::each_block_from(data, None, &limits, from_ns, |_| {}, |audio, speakers, _| {
        let (channels, len) = match audio {
            Audio::Int(b) => (b.channels, b.len),
            Audio::Float(b) => (b.channels, b.len),
        };
        assert_eq!(speakers.len(), usize::from(channels));
        counted += len as u64;
        Ok(ControlFlow::Continue(()))
    });
    if let Ok(decoded) = decoded {
        assert_eq!(decoded.samples, counted);
    }
    let Ok(Some(meter)) = pieria_loudness::measure_file(data, None, &limits) else {
        return;
    };
    let l = meter.loudness();
    assert!(l.integrated.is_none_or(f64::is_finite), "{l:?}");
    assert!(l.range.is_none_or(|r| r.is_finite() && r >= 0.0), "{l:?}");
    if let (Some(t), Some(s)) = (l.true_peak, l.sample_peak) {
        assert!(t.is_finite() && t >= s, "{l:?}");
    }
});
