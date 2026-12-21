//! An ID3v2 tag's chapters.

use super::{extended_header, first_text, frame, frame_data, resync, syncsafe};

/// The chapters of a whole ID3v2 tag: its `CHAP` frames (id3.org's ID3v2 Chapter Frame
/// Addendum), each an element ID, start and end times in milliseconds, two byte offsets, and
/// frames of its own, of which the title (`TIT2`) is read; in the tag's order, as ffprobe gives
/// them. A frame cut short ends the reading.
pub(crate) fn chapters(tag: &[u8]) -> Vec<crate::Chapter> {
    let mut out = Vec::new();
    let Some(&[_, _, _, major, _, flags, a, b, c, d]) = tag.get(..10) else {
        return out;
    };
    // ID3v2.2 has no chapter frames, and its compressed tags can't be read.
    if major < 3 {
        return out;
    }
    let size = usize::try_from(syncsafe([a, b, c, d])).unwrap_or(usize::MAX);
    let body = tag.get(10..).unwrap_or_default();
    let body = body.get(..size.min(body.len())).unwrap_or_default();
    let whole = if major < 4 && flags & 0x80 != 0 {
        resync(body)
    } else {
        body.to_vec()
    };
    let mut at = extended_header(&whole, major, flags);
    while let Some((id, frame_flags, data, next)) = frame(&whole, at, major) {
        at = next;
        if &id != b"CHAP" {
            continue;
        }
        if let Some(chapter) = frame_data(data, major, frame_flags).and_then(|d| chapter(&d, major))
        {
            out.push(chapter);
        }
    }
    out
}

/// A `CHAP` frame's chapter, from its data.
fn chapter(data: &[u8], major: u8) -> Option<crate::Chapter> {
    let id_end = data.iter().position(|&b| b == 0)?;
    let times = data.get(id_end.checked_add(1)?..)?;
    let (start, rest) = times.split_first_chunk::<4>()?;
    let (end, rest) = rest.split_first_chunk::<4>()?;
    let subframes = rest.get(8..)?;
    let ms = |b: &[u8; 4]| u64::from(u32::from_be_bytes(*b)) * 1_000_000;
    let (start_ns, end_ns) = (ms(start), ms(end));
    let mut title = None;
    let mut at = 0;
    while let Some((id, flags, sub, next)) = frame(subframes, at, major) {
        at = next;
        if &id == b"TIT2" && title.is_none() {
            title = frame_data(sub, major, flags).and_then(|d| first_text(&d));
        }
    }
    // A frame of its own whose header is whole but whose data runs past the chapter's makes
    // the chapter bogus, and ffprobe leaves it out; padding, or less than a header, doesn't.
    let left = subframes.get(at..).unwrap_or_default();
    if left.len() >= 10 && left.first().is_some_and(|&b| b != 0) {
        return None;
    }
    Some(crate::Chapter {
        start_ns,
        end_ns: (end_ns >= start_ns).then_some(end_ns),
        title: title.filter(|t| !t.is_empty()),
    })
}
