#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use pieria_pcm::Audio;

use super::*;
use crate::sink::Trim;

/// What decoding `data` pushed `chunk` bytes at a time within `limits` gives: each block's samples as
/// bits, after each push the place of the last frame, the bytes moved within the buffer, and the
/// most it held.
fn fed(data: &[u8], chunk: usize, limits: &Limits) -> (Vec<Vec<u32>>, Vec<u64>, usize, usize) {
    let mut blocks = Vec::new();
    let mut each = |audio: &Audio<'_>, _: &[u32]| {
        if let Audio::Float(b) = audio {
            blocks.push(b.samples.iter().map(|s| s.to_bits()).collect());
        }
        Ok(ControlFlow::Continue(()))
    };
    let mut sink = Sink::new(&mut each, Trim::default());
    let (mut frames, mut tally) = (Frames::dts(), Tally::default());
    let mut stream = ByteStream::default();
    let (mut places, mut moved, mut most) = (Vec::new(), 0, 0);
    for (n, bytes) in data.chunks(chunk).enumerate() {
        let (done, held) = (stream.at, stream.data.len());
        // Places in a file that has 8 bytes before each chunk.
        let place = (n * (chunk + 8)) as u64;
        stream.push_stated(bytes, Some(place), limits).unwrap();
        if stream.at < done {
            moved += held - done;
        }
        most = most.max(stream.data.len());
        let flow = stream.drain(&mut frames, &mut sink, &mut tally, false);
        assert!(flow.unwrap().is_continue());
        places.push(stream.last().place);
    }
    let _ = stream
        .drain(&mut frames, &mut sink, &mut tally, true)
        .unwrap();
    places.push(stream.last().place);
    (blocks, places, moved, most)
}

#[test]
fn small_chunks_dont_move_whats_held_each_time() {
    let file = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/files/dts.dts");
    let once = std::fs::read(file).unwrap();
    let data = once.repeat((6 * AHEAD).div_ceil(once.len()));
    let limits = Limits::default();
    let (whole, ..) = fed(&data, data.len(), &limits);
    assert!(whole.len() > 100);
    let chunk = 500;
    let (blocks, places, moved, most) = fed(&data, chunk, &limits);
    assert!(blocks == whole);
    assert!(moved <= data.len(), "{moved} of {}", data.len());
    assert!(most <= 3 * AHEAD, "{most}");
    // Room for what's ahead and little else: moved each time, with the same frames in the same places.
    let tight = Limits {
        max_allocation: (AHEAD + 2 * chunk) as u64,
        ..limits
    };
    let (blocks, tight_places, _, most) = fed(&data, chunk, &tight);
    assert!(blocks == whole && tight_places == places);
    assert!(most <= AHEAD + 2 * chunk, "{most}");
}
