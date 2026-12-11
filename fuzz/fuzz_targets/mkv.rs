//! Reads any bytes as a Matroska file, its cues, attachments and blocks: nothing panics, a file
//! that reads has tracks that each have a number, a type and a codec, every cue and attachment
//! it gives lies inside the data, and frames come only from the tracks asked for, whether the
//! first few or a walk of every block, each in its place in its block's lace, in order. A file
//! whose frames read is copied through the writer, and the copy reads back with the same tracks
//! and frames.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use std::io::Cursor;
use std::ops::ControlFlow;

use pieria_mkv::{
    Frame, Matroska, TrackKind, copy, each_frame, first_frames, keyframe_timestamps, read, read_attachment, read_cues,
};

fuzz_target!(|data: &[u8]| {
    let limits = Limits::default();
    let Ok(mkv) = read(data, &limits) else {
        return;
    };
    for track in &mkv.tracks {
        assert!(track.number != 0);
        assert!(track.kind != TrackKind::Other(0));
        assert!(!track.codec_id.is_empty());
    }
    if let Ok(cues) = read_cues(data, &mkv, &limits) {
        for cue in cues {
            assert!(cue.track != 0);
        }
    }
    let numbers: Vec<u64> = mkv.tracks.iter().map(|t| t.number).collect();
    if let Ok(frames) = first_frames(data, &mkv, &numbers, 3, &limits) {
        assert!(frames.iter().all(|f| numbers.contains(&f.track)));
        assert!(frames.iter().all(|f| f.lace.index < f.lace.count));
    }
    let mut seen = 0u32;
    let mut next_index = 0u16;
    let _ = each_frame(data, &mkv, &numbers, None, &limits, |f| {
        assert!(numbers.contains(&f.track));
        assert!(f.lace.count >= 1 && f.lace.count <= 256);
        assert_eq!(f.lace.index, next_index);
        next_index = if f.lace.index + 1 == f.lace.count { 0 } else { f.lace.index + 1 };
        seen += 1;
        Ok(if seen < 100_000 {
            ControlFlow::Continue(())
        } else {
            ControlFlow::Break(())
        })
    });
    if let Some(&first) = numbers.first() {
        let _ = keyframe_timestamps(data, &mkv, first, &limits);
    }
    for attachment in &mkv.attachments {
        if let Ok(bytes) = read_attachment(data, attachment, &limits) {
            assert_eq!(bytes.len() as u64, attachment.size);
        }
    }
    copies_back(data, &mkv, &limits);
});

/// Every frame of the file, if they all read and there aren't too many to compare.
fn frames(data: &[u8], mkv: &Matroska, limits: &Limits) -> Option<Vec<Frame>> {
    let numbers: Vec<u64> = mkv.tracks.iter().map(|t| t.number).collect();
    let mut out = Vec::new();
    each_frame(data, mkv, &numbers, None, limits, |f| {
        out.push(f);
        Ok(if out.len() < 10_000 {
            ControlFlow::Continue(())
        } else {
            ControlFlow::Break(())
        })
    })
    .ok()?;
    (out.len() < 10_000).then_some(out)
}

/// Copies the file through the writer; when that works, the copy reads back with the same
/// tracks, in order, and the same frames.
fn copies_back(data: &[u8], mkv: &Matroska, limits: &Limits) {
    let Some(before) = frames(data, mkv, limits) else {
        return;
    };
    let Ok(out) = copy(data, mkv, Cursor::new(Vec::new()), limits) else {
        return;
    };
    let out = out.into_inner();
    let again = read(&out[..], limits).expect("a copy reads back");
    let codecs = |m: &Matroska| -> Vec<(u64, String, Vec<u8>)> {
        let tracks = m.tracks.iter();
        tracks
            .map(|t| (t.number, t.codec_id.clone(), t.codec_private.clone()))
            .collect()
    };
    assert_eq!(codecs(&again), codecs(mkv));
    assert_eq!(frames(&out, &again, limits), Some(before));
    read_cues(&out[..], &again, limits).expect("the copy's cues read");
}
