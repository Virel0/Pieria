//! Reads any bytes as AAC in LATM: as a run of LOAS frames, each element read with its config
//! in it, and as a config given apart (its length the first byte) followed by elements cut by
//! a length byte each, as Matroska's `A_MS/ACM` private data would give a config; each payload
//! is decoded by a decoder the first config makes. Nothing panics, a payload is never longer
//! than its element, an element read gives the config in force, and every frame decoded gives
//! 1024 samples a channel, or 2048 with SBR.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_aac::{Decoder, FRAME};
use pieria_headers::latm::{
    Demuxer, first_config, loas_elements, parse_stream_mux_config, wave_format_config,
};

/// Reads `elements` with `demuxer`, decoding each payload with a decoder its first config
/// makes.
fn read<'a>(mut demuxer: Demuxer, in_band: bool, elements: impl Iterator<Item = &'a [u8]>) {
    let mut decoder: Option<Decoder> = None;
    for element in elements {
        let Ok(payload) = demuxer.element(element, in_band) else {
            continue;
        };
        assert!(payload.data.len() <= element.len());
        let (data, config) = (payload.data.to_vec(), payload.config);
        assert_eq!(demuxer.config().copied(), Some(config));
        if decoder.is_none() {
            decoder = Decoder::from_config(&config.audio).ok();
        }
        let Some(d) = decoder.as_mut() else {
            continue;
        };
        if let Ok(block) = d.decode(&data) {
            assert!(block.len == FRAME || block.len == 2 * FRAME);
            assert_eq!(block.samples.len(), block.len * usize::from(block.channels));
        }
    }
}

fuzz_target!(|data: &[u8]| {
    let found = first_config(loas_elements(data));
    read(Demuxer::new(), true, loas_elements(data));
    if let Some(config) = found {
        read(Demuxer::with_config(config), true, loas_elements(data));
    }
    let _ = wave_format_config(data);
    let Some((&n, rest)) = data.split_first() else {
        return;
    };
    let Some((config, mut rest)) = rest.split_at_checked(usize::from(n)) else {
        return;
    };
    let Ok(config) = parse_stream_mux_config(config) else {
        return;
    };
    let elements = std::iter::from_fn(move || {
        let (&len, after) = rest.split_first()?;
        let (element, after) = after.split_at_checked(usize::from(len))?;
        rest = after;
        Some(element)
    });
    read(Demuxer::with_config(config), false, elements);
});
