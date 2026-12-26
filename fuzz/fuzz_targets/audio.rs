//! Any bytes as a file, through what `pieria loudness` runs: `pieria-audio` picks and decodes
//! its first audio stream, and `pieria-loudness` measures it. Nothing panics; every block's
//! speakers match its channels; the samples handed out add up to what the decoder says; and
//! whatever is measured is a finite number, the true peak never below the sample peak. Decoded
//! again from a time the last byte gives, as `pieria pcm` does, with Matroska's cues, MP4's
//! sample tables and AVI's index to seek by, the same holds, and with each block's time told, as `pieria transcode`
//! does, that is a finite number too.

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
    // Drive the exact-frame DTS reader beyond valid authoring metadata
    // with arbitrary compressed payloads and independently varying trim.
    if let Some((trim, bytes)) = data.split_at_checked(4) {
        let bytes = &bytes[..bytes.len().min(131072)];
        let mut file = b"DTSHDHDR".to_vec();
        file.extend(16u64.to_be_bytes());
        file.extend([0; 16]);
        file.extend(b"AUPR-HDR");
        file.extend(21u64.to_be_bytes());
        file.extend([0, 0, 5, 0, 0xbb, 0x80, 0, 0, 1, 0, 2, 0, 0, 0, 0]);
        file.extend(&trim[..2]);
        file.extend([0, 0]);
        file.extend(&trim[2..]);
        file.extend(b"STRMDATA");
        file.extend((bytes.len() as u64).to_be_bytes());
        file.extend(bytes);
        let keep = u16::from_be_bytes([trim[0], trim[1]]);
        if let Ok(d) =
            pieria_audio::each_block(&file, None, &limits, |_, _| Ok(ControlFlow::Continue(())))
        {
            assert!(keep == 0 || d.samples == u64::from(keep));
        }
    }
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
    let from_ns = data.last().map_or(0, |&b| u64::from(b) * 40_000_000);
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
    // From the start and from there, with each block's place by its container's time.
    for from_ns in [None, Some(from_ns)] {
        let mut counted = 0u64;
        let decoded = pieria_audio::each_block_timed(data, None, &limits, from_ns, |audio, speakers, timed| {
            let (channels, len) = match audio {
                Audio::Int(b) => (b.channels, b.len),
                Audio::Float(b) => (b.channels, b.len),
            };
            assert_eq!(speakers.len(), usize::from(channels));
            assert!(timed.is_none_or(|t| t.at.is_finite() && t.within >= 0.0), "{timed:?}");
            counted += len as u64;
            Ok(ControlFlow::Continue(()))
        });
        if let Ok(decoded) = decoded {
            assert_eq!(decoded.samples, counted);
        }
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
