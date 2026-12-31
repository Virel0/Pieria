//! The path of [`crate::Preset::LIVE`]'s inter frames, written for speed: planes that hold
//! a sample in a byte at 8 bits and in 16 bits at 10, with borders that repeat the frame's
//! edges so that no block near one is a special case; a superblock searched in buffers its
//! thread keeps; and no vector made for a block. It gives the streams the fast search of
//! `crate::search` gives with the same choices, which a test holds it to
//! (`docs/decisions/av1-encoder.md`).

pub(crate) mod cdef;
pub(crate) mod cell;
pub(crate) mod field;
pub(crate) mod motion;
pub(crate) mod planes;
pub(crate) mod predict;
pub(crate) mod sample;
pub(crate) mod source;
pub(crate) mod trial;

pub(crate) use planes::{Frame, Plane};
pub(crate) use sample::Sample;

#[allow(missing_docs, clippy::all)]
pub(crate) fn knob(name: &str, default: i64) -> i64 {
    static KNOBS: std::sync::OnceLock<std::collections::HashMap<String, i64>> =
        std::sync::OnceLock::new();
    let all = KNOBS.get_or_init(|| {
        std::env::vars()
            .filter_map(|(k, v)| Some((k.strip_prefix("K_")?.to_string(), v.parse().ok()?)))
            .collect()
    });
    all.get(name).copied().unwrap_or(default)
}
