//! The random streams decode whole, to the pictures the parser that wrote them made, and the
//! committed ones hold what they are for.

use pieria_core::Limits;
use pieria_headers::nal::annex_b;

use super::{committed, stream};
use crate::craft::tests::decode;
use crate::{Decoder, Frame, Tool};

#[test]
fn random_streams_decode_to_what_was_written() {
    for seed in 0..40 {
        let (bytes, written) = stream(seed, 96, |_| {});
        let (frames, stats) = decode(&bytes);
        assert_eq!(stats.pictures, written.len() as u64, "{seed}");
        assert_eq!(stats.frames, stats.pictures, "{seed}");
        let lost = stats.damaged_slices + stats.skipped_slices + stats.concealed_blocks;
        assert_eq!(lost + stats.missing_references, 0, "{seed}");
        assert!(frames == written, "{seed}: other samples than written");
    }
}

#[cfg(debug_assertions)]
#[test]
fn committed_streams_hold_what_they_are_for() {
    let count = |name: &str, tool: Tool| {
        let streams = committed();
        let (_, stream) = streams.iter().find(|s| s.0 == name).unwrap();
        let mut d = Decoder::new(&Limits::default());
        let mut sink = |_: &Frame<'_>| Ok(());
        for nal in annex_b(stream) {
            d.push(nal, &mut sink).unwrap();
        }
        d.finish(&mut sink).unwrap();
        d.tool_count(tool)
    };
    assert!(count("random-long-term", Tool::LongTerm) > 100);
    assert!(count("random-quarters", Tool::PartNxN) > 10);
    assert!(count("random-merge-level", Tool::MergeParallel) > 10);
    assert!(count("random-merge-level", Tool::WavefrontNarrow) > 10);
}
