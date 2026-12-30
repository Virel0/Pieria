//! MPEG-4 Part 2 in Matroska as files made from AVI hold it ([`ShownOrder`]): the codec named by a
//! `BITMAPINFOHEADER` (`V_MS/VFW/FOURCC`), the chunks as AVI stores them, DivX's packed ones among
//! them, and the timestamps mostly in decoding order.

use pieria_avi::{Unpacker, VideoCodec, bitmap_info, video_codec};
use pieria_headers::mpeg4::{PictureType, pictures};
use pieria_mkv::Track;

/// The most frames held for their times: more than any encoder puts between two references.
const MOST: usize = 64;

/// A frame and when it's shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    /// Its presentation time, in the file's ticks.
    pub pts: i64,
    /// Whether decoding can start at it.
    pub keyframe: bool,
    /// Its data.
    pub data: Vec<u8>,
}

/// A frame held with the reference frame it follows, or that frame.
#[derive(Debug)]
struct Held {
    /// The timestamp at its place in the file.
    at: i64,
    keyframe: bool,
    data: Vec<u8>,
}

/// The frames of a Matroska video track with their presentation times: the timestamps it stores, but
/// for MPEG-4 Part 2 in a file made from AVI.
#[derive(Debug)]
pub struct ShownOrder(Option<VfwOrder>);

impl ShownOrder {
    /// One for `track`, or for a track that isn't there.
    pub fn new(track: Option<&Track>) -> Self {
        Self(track.and_then(VfwOrder::new))
    }

    /// Takes the next frame the file holds, and gives those whose times are now known, in the order
    /// they're decoded.
    pub fn take(&mut self, f: Shown) -> Vec<Shown> {
        match &mut self.0 {
            Some(order) => order.take(f.pts, f.keyframe, f.data),
            None => vec![f],
        }
    }

    /// The frames left at the end.
    pub fn finish(&mut self) -> Vec<Shown> {
        self.0.as_mut().map(VfwOrder::finish).unwrap_or_default()
    }
}

/// Gives each frame of such a track its presentation time. A B-frame is shown before the reference
/// frame stored just before it: where its timestamp is before that frame's too, the two are
/// presentation times and stay; where it isn't they are decoding times, a frame ahead, so a B-frame
/// takes the timestamp before its own, and the reference frame the last before the next one's.
#[derive(Debug)]
struct VfwOrder {
    packed: Unpacker,
    /// The places so far, and the last timestamp and the ticks before it since the one before.
    places: u64,
    last: Option<(i64, i64)>,
    /// A reference frame and the B-frames after it.
    group: Vec<Held>,
}

impl VfwOrder {
    fn new(track: &Track) -> Option<Self> {
        let setup = vfw_mpeg4(track)?;
        Some(Self {
            packed: Unpacker::new(&setup),
            places: 0,
            last: None,
            group: Vec::new(),
        })
    }

    fn take(&mut self, timestamp: i64, keyframe: bool, data: Vec<u8>) -> Vec<Shown> {
        let step = self.last.map_or(0, |(at, _)| timestamp.saturating_sub(at));
        self.last = Some((timestamp, step));
        let place = self.places;
        self.places = place.saturating_add(1);
        let mut out = Vec::new();
        // Every place holds a frame here, so each is given at the one just taken.
        for f in self.packed.take(place, data, keyframe) {
            self.hold(timestamp, f.keyframe, f.data, &mut out);
        }
        out
    }

    fn finish(&mut self) -> Vec<Shown> {
        let mut out = Vec::new();
        let (mut at, step) = self.last.unwrap_or_default();
        for f in self.packed.finish() {
            at = at.saturating_add(step);
            self.hold(at, f.keyframe, f.data, &mut out);
        }
        self.give(&mut out);
        out
    }

    fn hold(&mut self, at: i64, keyframe: bool, data: Vec<u8>, out: &mut Vec<Shown>) {
        let between = pictures(&data)
            .next()
            .is_some_and(|(_, kind)| kind == PictureType::B);
        if !between || self.group.len() >= MOST {
            self.give(out);
        }
        self.group.push(Held { at, keyframe, data });
    }

    /// Gives the frames held, a reference frame and those shown before it.
    fn give(&mut self, out: &mut Vec<Shown>) {
        let times: Vec<i64> = self.group.iter().map(|h| h.at).collect();
        let stored = matches!(times.as_slice(), [reference, first, ..] if first < reference);
        let last = times.last().copied().unwrap_or_default();
        let before = std::iter::once(last).chain(times);
        for (h, before) in self.group.drain(..).zip(before) {
            out.push(Shown {
                pts: if stored { h.at } else { before },
                keyframe: h.keyframe,
                data: h.data,
            });
        }
    }
}

/// The headers in the private data of a `V_MS/VFW/FOURCC` track that holds MPEG-4 Part 2.
pub(crate) fn vfw_mpeg4(track: &Track) -> Option<Vec<u8>> {
    if track.codec_id != "V_MS/VFW/FOURCC" {
        return None;
    }
    let b = bitmap_info(&track.codec_private, 0).ok()?;
    (video_codec(b.compression) == VideoCodec::Mpeg4Part2).then_some(b.extra)
}

#[cfg(test)]
mod tests;
