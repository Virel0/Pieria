//! An ID3v2 tag's pictures.

use crate::tags::pictures::HEAD;

use super::{extended_header, first_text, frame, frame_data, resync, syncsafe};

/// The pictures of a whole ID3v2 tag: its `APIC` frames (ID3v2.3 and 2.4: a text encoding, a
/// media type ended by a zero, a picture type, a description ended as its encoding ends
/// strings, then the picture) and ID3v2.2's `PIC` frames (a three-letter format in place of
/// the media type), each as its media type, description and size. A frame cut short ends the
/// reading.
pub(in crate::tags) fn pictures(tag: &[u8]) -> Vec<crate::tags::pictures::Picture> {
    let mut out = Vec::new();
    let Some(&[_, _, _, major, _, flags, a, b, c, d]) = tag.get(..10) else {
        return out;
    };
    if major == 2 && flags & 0x40 != 0 {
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
        let short = major == 2 && id == *b"PIC ";
        if &id != b"APIC" && !short {
            continue;
        }
        if let Some(picture) = frame_data(data, major, frame_flags).and_then(|d| picture(&d, short))
        {
            out.push(picture);
        }
    }
    out
}

/// A picture frame's media type, description and size, from its data.
fn picture(data: &[u8], short: bool) -> Option<crate::tags::pictures::Picture> {
    let (&encoding, rest) = data.split_first()?;
    let (media_type, rest) = if short {
        let (format, rest) = rest.split_first_chunk::<3>()?;
        let media_type = match format.to_ascii_uppercase().as_slice() {
            b"JPG" => "image/jpeg".to_owned(),
            b"PNG" => "image/png".to_owned(),
            other => String::from_utf8_lossy(other).into_owned(),
        };
        (media_type, rest)
    } else {
        let end = rest.iter().position(|&b| b == 0)?;
        let media_type = String::from_utf8_lossy(rest.get(..end)?).into_owned();
        (media_type, rest.get(end.checked_add(1)?..)?)
    };
    // The picture type, then the description.
    let rest = rest.get(1..)?;
    let wide = encoding == 1 || encoding == 2;
    let end = if wide {
        rest.as_chunks::<2>().0.iter().position(|p| *p == [0, 0])? * 2 + 2
    } else {
        rest.iter().position(|&b| b == 0)? + 1
    };
    let text = [&[encoding][..], rest.get(..end)?].concat();
    let description = first_text(&text).unwrap_or_default();
    let data = rest.get(end..)?;
    Some(crate::tags::pictures::Picture {
        media_type,
        description,
        size: u64::try_from(data.len()).ok()?,
        head: data.get(..HEAD).unwrap_or(data).to_vec(),
    })
}
