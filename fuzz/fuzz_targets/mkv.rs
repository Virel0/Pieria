//! Reads any bytes as a Matroska file, its cues, attachments and blocks: nothing panics, a file
//! that reads has tracks that each have a number, a type and a codec, every cue and attachment
//! it gives lies inside the data, and frames come only from the tracks asked for, whether the
//! first few or a walk of every block, each in its place in its block's lace, in order. A file
//! whose frames read is copied through the writer, and the copy reads back with the same tracks,
//! frames (block additions included), segment links, chapter links, tag target type names,
//! video settings (colour, HDR mastering metadata, stereo mode, projection) and block addition
//! mappings, and holds only values RFC 9559 allows for them.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use std::io::Cursor;
use std::ops::ControlFlow;

use pieria_mkv::{
    Chapter, Frame, Mastering, Matroska, TrackKind, copy, each_frame, first_frames, keyframe_timestamps, read, read_attachment,
    read_cues,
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
    assert_eq!(metadata(&again), metadata(mkv));
    // Each track's MaxBlockAdditionID is the source's, raised to its frames' highest BlockAddID.
    let highest = |m: &Matroska| -> Vec<u64> {
        let seen = |number| before.iter().filter(move |f| f.track == number).flat_map(|f| &f.additions);
        let tracks = m.tracks.iter();
        tracks.map(|t| seen(t.number).map(|a| a.id).fold(t.max_block_addition_id, u64::max)).collect()
    };
    let declared: Vec<u64> = again.tracks.iter().map(|t| t.max_block_addition_id).collect();
    assert_eq!(declared, highest(mkv));
    let after = frames(&out, &again, limits);
    if let Some(after) = &after {
        spec_valid(&again, after);
    }
    assert_eq!(after, Some(before));
    read_cues(&out[..], &again, limits).expect("the copy's cues read");
}

/// What a copy keeps beside the codecs and frames, as text so that a float that's not a number
/// compares equal to itself: the segment links, each track's video settings and block addition
/// mappings, the segment links of the chapters in editions that have any, and the target type
/// names and simple tags of tags that hold any.
fn metadata(m: &Matroska) -> String {
    fn links(chapters: &[Chapter], out: &mut Vec<Option<[u8; 16]>>) {
        for c in chapters {
            out.push(c.segment_uuid);
            links(&c.chapters, out);
        }
    }
    let mut chapters = Vec::new();
    for e in m.chapters.iter().filter(|e| !e.chapters.is_empty()) {
        links(&e.chapters, &mut chapters);
    }
    let tracks: Vec<_> = m
        .tracks
        .iter()
        .map(|t| (&t.video, &t.block_additions))
        .collect();
    let tags: Vec<_> = m
        .tags
        .iter()
        .filter(|t| !t.simple_tags.is_empty())
        .map(|t| (&t.target_type, &t.simple_tags))
        .collect();
    format!(
        "{:?}",
        ((m.segment_uuid, m.prev_uuid, m.next_uuid), tracks, chapters, tags)
    )
}

/// Checks the copy holds only what RFC 9559 allows: no UUID of all zeros, mastering display
/// chromaticities from 0 to 1 and luminances finite and not below 0, projection rotations in
/// range, no BlockAddID of 0, additions only on a block's first frame, and each track's
/// MaxBlockAdditionID at least its frames' highest BlockAddID.
fn spec_valid(m: &Matroska, frames: &[Frame]) {
    fn chapters(list: &[Chapter]) {
        for c in list {
            assert_ne!(c.segment_uuid, Some([0; 16]));
            chapters(&c.chapters);
        }
    }
    for uuid in [m.segment_uuid, m.prev_uuid, m.next_uuid] {
        assert_ne!(uuid, Some([0; 16]));
    }
    m.chapters.iter().for_each(|e| chapters(&e.chapters));
    for t in &m.tracks {
        let Some(video) = &t.video else {
            continue;
        };
        if let Some(Mastering {
            red_x,
            red_y,
            green_x,
            green_y,
            blue_x,
            blue_y,
            white_x,
            white_y,
            luminance_max,
            luminance_min,
        }) = video.colour.and_then(|c| c.mastering)
        {
            let xy = [red_x, red_y, green_x, green_y, blue_x, blue_y, white_x, white_y];
            assert!(xy.into_iter().flatten().all(|v| (0.0..=1.0).contains(&v)));
            let light = [luminance_max, luminance_min];
            assert!(light.into_iter().flatten().all(|v| v.is_finite() && v >= 0.0));
        }
        if let Some(p) = &video.projection {
            assert!((-180.0..=180.0).contains(&p.yaw));
            assert!((-90.0..=90.0).contains(&p.pitch));
            assert!((-180.0..=180.0).contains(&p.roll));
        }
    }
    for f in frames {
        assert!(f.additions.is_empty() || f.lace.index == 0);
        for more in &f.additions {
            assert_ne!(more.id, 0);
            let track = m.tracks.iter().find(|t| t.number == f.track);
            assert!(track.is_some_and(|t| t.max_block_addition_id >= more.id));
        }
    }
}
