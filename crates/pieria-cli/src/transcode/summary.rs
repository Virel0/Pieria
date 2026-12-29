//! What a run says it did.

use std::time::Instant;

use super::Summary;
use super::encode::Encoded;
use super::options::Options;

/// What a run says it did, of a source that wasn't cut short.
pub(super) fn summary(
    o: &Options,
    (decode_api, decoder): (&'static str, String),
    encoded: Encoded,
    started: Instant,
) -> Summary {
    Summary {
        decode_api,
        decoder,
        encode_api: encoded.api,
        encoder: encoded.device,
        codec: o.encoder.codec.name(),
        format: o.format().name(),
        width: encoded.size[0],
        height: encoded.size[1],
        bit_depth: encoded.depth,
        segments: encoded.segments,
        pictures: encoded.pictures,
        video_bytes: encoded.video_bytes,
        audio_frames: encoded.audio_frames,
        cut_short_at: None,
        wall_seconds: started.elapsed().as_secs_f64(),
    }
}
