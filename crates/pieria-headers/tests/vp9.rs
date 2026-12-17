//! Reads every frame of the streams `tests/files/vp9/make.sh` made with ffmpeg's libvpx-vp9, and
//! checks each superframe index and each uncompressed header field against what ffmpeg's
//! `trace_headers` filter printed for the same frame, and the frames shown against those
//! ffprobe put out.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

use std::collections::HashMap;
use std::path::PathBuf;

use pieria_headers::vp9::{self, Frame, FrameHeader, Stream};

const STREAMS: [&str; 10] = [
    "altref",
    "ten-bit",
    "segments",
    "resilient",
    "tiles",
    "tile-rows",
    "odd",
    "lossless",
    "four-four-four",
    "twelve-bit",
];

fn path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files/vp9")
        .join(name)
}

/// The chunks of an IVF file: each frame's data after its 12-byte header.
fn chunks(name: &str) -> Vec<Vec<u8>> {
    let data = std::fs::read(path(&format!("{name}.ivf"))).unwrap();
    assert_eq!(&data[..4], b"DKIF");
    let mut at = usize::from(u16::from_le_bytes([data[6], data[7]]));
    let mut out = Vec::new();
    while at + 12 <= data.len() {
        let size = u32::from_le_bytes(data[at..at + 4].try_into().unwrap()) as usize;
        out.push(data[at + 12..at + 12 + size].to_vec());
        at += 12 + size;
    }
    out
}

/// What the trace says: each superframe index's frame sizes, and each frame's fields (by
/// name, the last value of each) with its summary line, in decoding order.
struct Trace {
    indexes: Vec<Vec<usize>>,
    frames: Vec<(HashMap<String, i64>, String)>,
}

fn trace(name: &str) -> Trace {
    let text = std::fs::read_to_string(path(&format!("{name}.trace"))).unwrap();
    let mut t = Trace {
        indexes: Vec::new(),
        frames: Vec::new(),
    };
    let mut in_index = false;
    for line in text.lines() {
        match line {
            "Superframe Index" => {
                in_index = true;
                t.indexes.push(Vec::new());
            }
            "Frame" => {
                in_index = false;
                t.frames.push((HashMap::new(), String::new()));
            }
            l if l.starts_with("Frame: ") => t.frames.last_mut().unwrap().1 = l.to_owned(),
            l => {
                let mut parts = l.split_whitespace().skip(1);
                let (field, value) = (parts.next().unwrap(), parts.next().unwrap());
                let value: i64 = value.parse().unwrap();
                if in_index {
                    if field.starts_with("frame_sizes") {
                        t.indexes.last_mut().unwrap().push(value as usize);
                    }
                } else {
                    t.frames
                        .last_mut()
                        .unwrap()
                        .0
                        .insert(field.to_owned(), value);
                }
            }
        }
    }
    t
}

#[test]
fn splits_superframes_as_their_index_says() {
    let mut superframes = 0;
    for name in STREAMS {
        let t = trace(name);
        let mut indexes = t.indexes.iter();
        let mut frames = 0;
        for chunk in chunks(name) {
            let split = vp9::frames(&chunk).unwrap();
            if split.len() > 1 {
                let sizes: Vec<usize> = split.iter().map(|f| f.len()).collect();
                assert_eq!(&sizes, indexes.next().unwrap(), "{name}");
                superframes += 1;
            }
            frames += split.len();
        }
        assert!(indexes.next().is_none(), "{name}");
        assert_eq!(frames, t.frames.len(), "{name}");
    }
    assert!(superframes >= 4);
}

/// Every field of `h` the trace printed, by the trace's names.
fn fields(h: &FrameHeader) -> Vec<(String, i64)> {
    let b = |v: bool| i64::from(v);
    let mut f: Vec<(String, i64)> = vec![
        ("frame_type".into(), b(!h.key_frame)),
        ("show_frame".into(), b(h.show_frame)),
        ("error_resilient_mode".into(), b(h.error_resilient_mode)),
        ("intra_only".into(), b(h.intra_only)),
        ("reset_frame_context".into(), h.reset_frame_context.into()),
        ("ten_or_twelve_bit".into(), b(h.color.bit_depth == 12)),
        ("color_space".into(), h.color.color_space.into()),
        ("color_range".into(), b(h.color.color_range)),
        ("subsampling_x".into(), b(h.color.subsampling[0])),
        ("subsampling_y".into(), b(h.color.subsampling[1])),
        ("refresh_frame_flags".into(), h.refresh_frame_flags.into()),
        ("frame_width_minus_1".into(), i64::from(h.size[0]) - 1),
        ("frame_height_minus_1".into(), i64::from(h.size[1]) - 1),
        (
            "allow_high_precision_mv".into(),
            b(h.allow_high_precision_mv),
        ),
        (
            "is_filter_switchable".into(),
            b(h.interpolation_filter == vp9::SWITCHABLE),
        ),
        ("refresh_frame_context".into(), b(h.refresh_frame_context)),
        (
            "frame_parallel_decoding_mode".into(),
            b(h.frame_parallel_decoding_mode),
        ),
        ("frame_context_idx".into(), h.coded_frame_context_idx.into()),
        ("loop_filter_level".into(), h.loop_filter.level.into()),
        (
            "loop_filter_sharpness".into(),
            h.loop_filter.sharpness.into(),
        ),
        (
            "loop_filter_delta_enabled".into(),
            b(h.loop_filter.delta_enabled),
        ),
        (
            "loop_filter_delta_update".into(),
            b(h.loop_filter.delta_update),
        ),
        ("base_q_idx".into(), h.quantization.base_q_idx.into()),
        ("segmentation_enabled".into(), b(h.segmentation.enabled)),
        (
            "segmentation_update_map".into(),
            b(h.segmentation.update_map),
        ),
        (
            "segmentation_temporal_update".into(),
            b(h.segmentation.temporal_update),
        ),
        (
            "segmentation_update_data".into(),
            b(h.segmentation.update_data),
        ),
        (
            "segmentation_abs_or_delta_update".into(),
            b(h.segmentation.abs_or_delta_update),
        ),
        ("tile_cols_log2".into(), h.tile_cols_log2.into()),
        ("tile_rows_log2".into(), h.tile_rows_log2.into()),
        ("header_size_in_bytes".into(), h.compressed_size.into()),
    ];
    for i in 0..3 {
        f.push((format!("ref_frame_idx[{i}]"), h.ref_frame_idx[i].into()));
        f.push((
            format!("ref_frame_sign_bias[{}]", i + 1),
            b(h.ref_frame_sign_bias[i + 1]),
        ));
    }
    for (i, d) in h.loop_filter.ref_deltas.iter().enumerate() {
        f.push((format!("loop_filter_ref_deltas[{i}]"), (*d).into()));
    }
    for (i, d) in h.loop_filter.mode_deltas.iter().enumerate() {
        f.push((format!("loop_filter_mode_deltas[{i}]"), (*d).into()));
    }
    for (i, p) in h.segmentation.tree_probs.iter().enumerate() {
        f.push((format!("segmentation_tree_probs[{i}].prob"), (*p).into()));
    }
    for (i, p) in h.segmentation.pred_probs.iter().enumerate() {
        f.push((format!("segmentation_pred_prob[{i}].prob"), (*p).into()));
    }
    for s in 0..8 {
        for j in 0..4 {
            let (on, d) = (
                h.segmentation.feature_enabled[s][j],
                h.segmentation.feature_data[s][j],
            );
            f.push((format!("feature_enabled[{s}][{j}]"), b(on)));
            f.push((format!("feature_value[{s}][{j}]"), i64::from(d).abs()));
            f.push((format!("feature_sign[{s}][{j}]"), b(d < 0)));
        }
    }
    f
}

#[test]
fn reads_each_header_as_ffmpeg_traces_it() {
    let mut checked = 0;
    for name in STREAMS {
        let t = trace(name);
        let mut stream = Stream::new();
        let mut traced = t.frames.iter();
        for chunk in chunks(name) {
            for data in vp9::frames(&chunk).unwrap() {
                let (fields_traced, summary) = traced.next().unwrap();
                let Some(Frame::Decode { header, .. }) = stream.frame(data).unwrap() else {
                    panic!("{name}: a frame not decoded");
                };
                for (field, value) in fields(&header) {
                    if let Some(want) = fields_traced.get(&field) {
                        assert_eq!(value, *want, "{name}: {field}");
                        checked += 1;
                    }
                }
                let [w, h] = header.size;
                let sub = u8::from(header.color.subsampling[0]);
                let tiles = (1 << header.tile_cols_log2, 1 << header.tile_rows_log2);
                let want = format!(
                    "Frame:  size {w}x{h}  subsample {sub}x{}  bit_depth {}  tiles {}x{}.",
                    u8::from(header.color.subsampling[1]),
                    header.color.bit_depth,
                    tiles.0,
                    tiles.1
                );
                assert_eq!(*summary, want, "{name}");
            }
        }
        assert!(traced.next().is_none());
    }
    assert!(checked > 2000, "{checked}");
}

#[test]
fn shows_the_frames_ffprobe_puts_out() {
    for name in STREAMS {
        let listed = std::fs::read_to_string(path(&format!("{name}.frames"))).unwrap();
        let want: Vec<[u32; 2]> = listed
            .lines()
            .map(|l| {
                let (w, h) = l.split_once(',').unwrap();
                [w.parse().unwrap(), h.parse().unwrap()]
            })
            .collect();
        let mut stream = Stream::new();
        let mut shown = Vec::new();
        let mut slots: HashMap<u8, [u32; 2]> = HashMap::new();
        for chunk in chunks(name) {
            for data in vp9::frames(&chunk).unwrap() {
                match stream.frame(data).unwrap().unwrap() {
                    Frame::Decode { header, decode } => {
                        assert!(usize::from(decode.slot) < vp9::MOST_SLOTS);
                        assert!(!decode.pictures.contains(&Some(decode.slot)));
                        slots.insert(decode.slot, header.size);
                        if header.show_frame {
                            shown.push(header.size);
                        }
                    }
                    Frame::Show { slot, stored } => {
                        assert_eq!(slots[&slot], stored.size);
                        shown.push(stored.size);
                    }
                }
            }
        }
        assert_eq!(shown, want, "{name}");
    }
}
