//! VP8's frame tag: the bytes before a frame's first partition, which say what kind of frame it
//! is and how large a key frame is (RFC 6386, 9.1). `pieria-vp8` decodes the rest.

use pieria_core::Error;

/// The bytes that follow a key frame's tag.
const START_CODE: [u8; 3] = [0x9D, 0x01, 0x2A];

/// What the bytes before a frame's first partition say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameTag {
    /// Whether it is a key frame, which is predicted from no other.
    pub key: bool,
    /// Which of the format's versions it is in, 0 to 3 so far: how motion is interpolated.
    pub version: u8,
    /// Whether the frame is shown.
    pub shown: bool,
    /// How many bytes the first partition holds.
    pub first_partition: u32,
    /// A key frame's size, which the frames after it have too.
    pub size: Option<KeySize>,
}

/// A key frame's size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeySize {
    /// Width in pixels, at most 16,383.
    pub width: u32,
    /// Height in pixels, at most 16,383.
    pub height: u32,
    /// How much larger the frame is meant to be shown, across and down: 0 for as it is, 1 for 5/4,
    /// 2 for 5/3 and 3 for twice. Decoding doesn't depend on it.
    pub scale: [u8; 2],
}

impl FrameTag {
    /// How many bytes it takes: 3, or 10 in a key frame.
    pub fn bytes(&self) -> usize {
        if self.key { 10 } else { 3 }
    }

    /// Reads the tag `frame` starts with.
    pub fn read(frame: &[u8]) -> Result<Self, Error> {
        let invalid = |what| Error::Invalid { at: 0, what };
        let cut = "a VP8 frame shorter than its tag";
        let (&[a, b, c], rest) = frame.split_first_chunk().ok_or(invalid(cut))?;
        let tag = u32::from_le_bytes([a, b, c, 0]);
        let key = tag & 1 == 0;
        let size = if key {
            let &[s0, s1, s2, w0, w1, h0, h1] = rest.first_chunk().ok_or(invalid(cut))?;
            if [s0, s1, s2] != START_CODE {
                return Err(invalid("a VP8 key frame without its start code"));
            }
            let [w, h] = [[w0, w1], [h0, h1]].map(u16::from_le_bytes);
            let size = KeySize {
                width: u32::from(w & 0x3FFF),
                height: u32::from(h & 0x3FFF),
                scale: [w, h].map(|s| (s >> 14) as u8),
            };
            if size.width == 0 || size.height == 0 {
                return Err(invalid("a VP8 key frame of no size"));
            }
            Some(size)
        } else {
            None
        };
        Ok(Self {
            key,
            version: (tag >> 1 & 7) as u8,
            shown: tag >> 4 & 1 == 1,
            first_partition: tag >> 5,
            size,
        })
    }
}

#[cfg(test)]
mod tests;
