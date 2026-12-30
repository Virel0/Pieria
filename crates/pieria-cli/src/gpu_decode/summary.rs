//! The summary `pieria gpu-decode` prints when the decode is done.

use std::time::Instant;

use pieria_gpu::decode::Codec;

use super::burn::Passed;
use super::run::Output;
use super::{Attempt, Summary, process};

/// The summary of a decode finished by `done`, after `redecoded` frames were decoded again,
/// with what burning in subtitles `passed` over, if they were.
pub(super) fn summary(
    done: &Attempt,
    wanted: &process::Wanted,
    output: &Output,
    (redecoded, passed): (u64, Option<Passed>),
    started: Instant,
) -> Summary {
    let (format, stats) = (done.format, done.stats);
    let [_, _, width, height] = format.crop;
    let [output_width, output_height] = wanted.scale.unwrap_or([width, height]);
    let output_depth = wanted.depth.unwrap_or(format.bit_depth);
    Summary {
        api: done.api,
        device: done.device.clone(),
        codec: match format.codec {
            Codec::H264 => "h264",
            Codec::H265 => "hevc",
            Codec::Av1 => "av1",
            Codec::Vc1 => "vc1",
            Codec::Vp8 => "vp8",
            Codec::Vp9 => "vp9",
            Codec::Mpeg2 => "mpeg2",
            Codec::Mpeg4 => "mpeg4",
        },
        profile_idc: format.profile_idc,
        level_idc: format.level_idc,
        width,
        height,
        coded_width: format.coded_extent[0],
        coded_height: format.coded_extent[1],
        interlaced: format.interlaced,
        bit_depth: format.bit_depth,
        output_width,
        output_height,
        pixel_format: match (output.is_y4m(), output_depth > 8) {
            (false, false) => "nv12",
            (false, true) => "p010",
            (true, false) => "yuv420p",
            (true, true) => "yuv420p10le",
        },
        frames: output.written,
        redecoded_frames: redecoded,
        skipped_slices: stats.skipped_slices,
        redundant_slices: stats.redundant_slices,
        dropped_pictures: stats.dropped_pictures,
        skipped_pictures: stats.skipped_pictures,
        missing_references: stats.missing_references,
        grain_left_out: stats.grain_left_out,
        wall_seconds: started.elapsed().as_secs_f64(),
        setup_seconds: done.setup.as_secs_f64(),
        decode_seconds: done.decode,
        pictures_per_second: if done.decode > 0.0 {
            done.produced as f64 / done.decode
        } else {
            0.0
        },
        shader_seconds: done.shader,
        shader_pictures_per_second: done
            .shader
            .filter(|&s| s > 0.0)
            .map(|s| output.written as f64 / s),
        subtitle_pictures_skipped: passed.map(|p| p.pictures),
        subtitle_times_held: passed.map(|p| p.times),
    }
}
