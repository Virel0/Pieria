//! The size and pixel shape of the source's pictures, as each picture's own sequence gives them.
//!
//! A picture scaled comes out of the decoder the size it was scaled to, whatever its source had, so
//! a recording that goes from one format to another midway would only be stretched. The parameter
//! sets or headers its frames are coded under say so.

use std::collections::{BTreeMap, VecDeque};

use pieria_gpu::decode::Codec;
use pieria_headers::vp9::{self, Frame as Vp9Frame};
use pieria_headers::{av1, h264, hevc, mpeg2, mpeg4, vp8};

/// A picture's width and height, and its pixels' width to height, square where it doesn't say.
pub(crate) type Shape = ([u32; 2], [u32; 2]);

/// The changes remembered: more than pictures wait to be shown.
const MOST: usize = 64;

/// The shapes of a stream's frames, as they're read.
pub(crate) struct Shapes {
    codec: Codec,
    /// Whether the stream says its pixels' shape, and not its container.
    pixels: bool,
    /// The sequence parameter sets by number, and each picture parameter set's.
    sequences: BTreeMap<u8, Shape>,
    pictures: BTreeMap<u8, u8>,
    vp9: vp9::Stream,
    now: Option<Shape>,
    /// Each shape with the number of the first frame that has it.
    changes: VecDeque<(u64, Shape)>,
}

impl Shapes {
    pub(crate) fn new(codec: Codec, pixels: bool) -> Self {
        Self {
            codec,
            pixels,
            sequences: BTreeMap::new(),
            pictures: BTreeMap::new(),
            vp9: vp9::Stream::new(),
            now: None,
            changes: VecDeque::new(),
        }
    }

    /// Reads the units of the frame numbered `frame`, or those before the first.
    pub(crate) fn read<U: AsRef<[u8]>>(&mut self, frame: u64, units: &[U]) {
        for unit in units {
            self.unit(unit.as_ref());
        }
        if let Some(now) = self.now
            && self.changes.back().is_none_or(|c| c.1 != now)
        {
            if self.changes.len() == MOST {
                self.changes.pop_front();
            }
            self.changes.push_back((frame, now));
        }
    }

    /// The shape of the frame numbered `frame`, where its headers read.
    pub(crate) fn of(&self, frame: Option<u64>) -> Option<Shape> {
        let frame = frame?;
        let had = self.changes.iter().rev().find(|c| c.0 <= frame);
        had.map(|c| c.1)
    }

    /// Notes what `unit` says; one that doesn't read is left to the decoder.
    fn unit(&mut self, unit: &[u8]) {
        let first = unit.first().copied().unwrap_or(0);
        match self.codec {
            Codec::H264 => match first & 0x1F {
                7 => {
                    if let Ok(s) = h264::parse_sps(unit) {
                        let pixels = s.sample_aspect_ratio.map(|(w, h)| (w.into(), h.into()));
                        self.sequence(s.id, ([s.width, s.height], pixels));
                    }
                }
                8 => self.picture(h264::picture_ids(unit).ok()),
                1 | 5 => self.slice(h264::slice_pps_id(unit).ok()),
                _ => {}
            },
            Codec::H265 => match (first >> 1) & 0x3F {
                33 => {
                    if let Ok(s) = hevc::parse_sps(unit) {
                        let pixels = s.sample_aspect_ratio.map(|(w, h)| (w.into(), h.into()));
                        self.sequence(s.id, ([s.width, s.height], pixels));
                    }
                }
                34 => self.picture(hevc::picture_ids(unit).ok()),
                0..=31 => self.slice(hevc::slice_pps_id(unit).ok()),
                _ => {}
            },
            Codec::Mpeg2 => {
                if mpeg2::starts_keyframe(unit)
                    && let Ok(Some(s)) = mpeg2::find_sequence(unit)
                {
                    self.now = Some(self.shape([s.width, s.height], s.sample_aspect_ratio()));
                }
            }
            Codec::Mpeg4 => {
                if let Some(s) = mpeg4::find_layer(unit) {
                    self.now = Some(self.shape([s.width, s.height], s.sample_aspect_ratio));
                }
            }
            Codec::Av1 => {
                if let Ok(Some(s)) = av1::find_sequence_header(unit) {
                    self.now = Some(self.shape([s.width, s.height], None));
                }
            }
            Codec::Vp8 => {
                if let Some(size) = vp8::FrameTag::read(unit).ok().and_then(|tag| tag.size) {
                    self.now = Some(self.shape([size.width, size.height], None));
                }
            }
            Codec::Vp9 => {
                for frame in vp9::frames(unit).unwrap_or_default() {
                    let size = match self.vp9.frame(frame) {
                        Ok(Some(Vp9Frame::Decode { header, .. })) if header.show_frame => {
                            Some(header.size)
                        }
                        Ok(Some(Vp9Frame::Show { stored, .. })) => Some(stored.size),
                        _ => None,
                    };
                    self.now = size.map(|size| self.shape(size, None)).or(self.now);
                }
            }
            _ => {}
        }
    }

    fn sequence(&mut self, id: u32, (size, pixels): ([u32; 2], Option<(u32, u32)>)) {
        if let Ok(id) = u8::try_from(id) {
            let shape = self.shape(size, pixels);
            self.sequences.insert(id, shape);
        }
    }

    fn picture(&mut self, ids: Option<(u8, u8)>) {
        self.pictures.extend(ids);
    }

    /// A slice coded under the picture parameter set numbered `id`.
    fn slice(&mut self, id: Option<u8>) {
        let sequence = id.and_then(|id| self.pictures.get(&id));
        let shape = sequence.and_then(|id| self.sequences.get(id));
        self.now = shape.copied().or(self.now);
    }

    fn shape(&self, size: [u32; 2], pixels: Option<(u32, u32)>) -> Shape {
        let said = pixels.filter(|&(w, h)| self.pixels && w > 0 && h > 0);
        let (w, h) = said.unwrap_or((1, 1));
        (size, [w, h])
    }
}

#[cfg(test)]
mod tests;
