//! An Opus packet's table of contents byte and how it splits into frames (RFC 6716, 3), in
//! the normal form and the self-delimiting form multistream packets use for every stream but
//! the last (appendix B).

use pieria_core::Error;

/// The most frames a packet may hold: 120 ms of 2.5 ms frames (3.2.5).
pub const MAX_FRAMES: usize = 48;
/// The longest a frame may be, in bytes (3.2.1).
pub const MAX_FRAME_BYTES: usize = 1275;
/// The most audio a packet may hold, in samples at 48 kHz: 120 ms.
pub const MAX_PACKET_SAMPLES: usize = 5760;

/// Which of Opus's coding modes a frame uses (3.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// SILK only, the linear prediction layer, for speech up to wideband.
    Silk,
    /// SILK up to 8 kHz with CELT above it.
    Hybrid,
    /// CELT only, the transform layer.
    Celt,
}

/// The audio bandwidth a frame codes (table 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Bandwidth {
    /// Up to 4 kHz.
    Narrow,
    /// Up to 6 kHz.
    Medium,
    /// Up to 8 kHz.
    Wide,
    /// Up to 12 kHz.
    SuperWide,
    /// Up to 20 kHz.
    Full,
}

/// What a packet's first byte, its table of contents, says (3.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Toc {
    /// The configuration, 0 to 31: mode, bandwidth and frame duration together (table 2).
    pub config: u8,
    /// Whether the frames are coded in stereo.
    pub stereo: bool,
    /// How the packet is split into frames, 0 to 3 (3.2).
    pub code: u8,
}

impl Toc {
    /// Reads a table of contents byte.
    pub fn new(byte: u8) -> Self {
        Self {
            config: byte >> 3,
            stereo: byte & 4 != 0,
            code: byte & 3,
        }
    }

    /// The coding mode.
    pub fn mode(self) -> Mode {
        match self.config {
            0..=11 => Mode::Silk,
            12..=15 => Mode::Hybrid,
            _ => Mode::Celt,
        }
    }

    /// The audio bandwidth.
    pub fn bandwidth(self) -> Bandwidth {
        match self.config {
            0..=3 => Bandwidth::Narrow,
            4..=7 => Bandwidth::Medium,
            8..=11 | 20..=23 => Bandwidth::Wide,
            12 | 13 | 24..=27 => Bandwidth::SuperWide,
            14 | 15 | 28..=31 => Bandwidth::Full,
            _ => Bandwidth::Narrow,
        }
    }

    /// Samples per frame at 48 kHz: 120 (2.5 ms) to 2880 (60 ms).
    pub fn frame_samples(self) -> usize {
        let index = u32::from(self.config & 3);
        match self.mode() {
            Mode::Silk if index == 3 => 2880,
            Mode::Silk => 480 << index,
            Mode::Hybrid => 480 << (index & 1),
            Mode::Celt => 120 << index,
        }
    }
}

/// A packet split into its frames.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Packet {
    /// The table of contents.
    pub toc: Toc,
    /// How many frames the packet holds, 1 to 48.
    pub count: usize,
    /// Where each frame starts in the packet, and its length in bytes; a length of 0 is a
    /// frame the encoder dropped, which the decoder conceals (3.2.1).
    pub frames: [(usize, usize); MAX_FRAMES],
    /// The packet's length in bytes: all of what was given, or for the self-delimiting form,
    /// up to the end of its last frame.
    pub len: usize,
}

impl Packet {
    /// Splits `data` into frames: the normal form when `self_delimited` is false, otherwise
    /// the form with the last frame's length coded too (appendix B). A packet breaking the
    /// rules of 3.4 is an error the caller can skip.
    pub fn parse(data: &[u8], self_delimited: bool) -> Result<Self, Error> {
        let (&first, _) = data.split_first().ok_or(Error::Truncated { at: 0 })?;
        let toc = Toc::new(first);
        let mut r = Reader { data, at: 1 };
        let mut sizes = [0usize; MAX_FRAMES];
        let count;
        let mut cbr = false;
        // Bytes left for the frames and padding, as the frame lengths are read.
        let mut left = data.len() - 1;
        // The last frame's length, when it isn't coded: what remains.
        let mut last;
        match toc.code {
            0 => {
                count = 1;
                last = left;
            }
            1 => {
                count = 2;
                cbr = true;
                if !self_delimited && !left.is_multiple_of(2) {
                    return Err(invalid("two equal Opus frames in an odd length"));
                }
                last = left / 2;
                sizes[0] = last;
            }
            2 => {
                count = 2;
                let (size, bytes) = r.size()?;
                left -= bytes;
                if size > left {
                    return Err(invalid("an Opus frame longer than its packet"));
                }
                sizes[0] = size;
                last = left - size;
            }
            _ => (count, cbr, left, last) = r.code3(toc, &mut sizes, self_delimited, left)?,
        }
        if self_delimited {
            let (n, bytes) = r.size()?;
            left = left.checked_sub(bytes).ok_or(r.short())?;
            if n > left {
                return Err(invalid("an Opus frame longer than its packet"));
            }
            if cbr {
                if n * count > left {
                    return Err(invalid("Opus frames longer than their packet"));
                }
                sizes.iter_mut().take(count).for_each(|s| *s = n);
            } else if n > last {
                return Err(invalid("an Opus frame longer than its packet"));
            }
            last = n;
        } else if last > MAX_FRAME_BYTES {
            return Err(invalid("an Opus frame over 1275 bytes"));
        }
        if let Some(s) = sizes.get_mut(count - 1) {
            *s = last;
        }
        let mut frames = [(0, 0); MAX_FRAMES];
        let mut at = r.at;
        for (frame, &size) in frames.iter_mut().zip(&sizes).take(count) {
            if size > MAX_FRAME_BYTES {
                return Err(invalid("an Opus frame over 1275 bytes"));
            }
            *frame = (at, size);
            at += size;
        }
        // The self-delimiting form checks the last length against what was left before its
        // own length bytes were read, as the reference decoder does; the frames must still end
        // within the data.
        if at > data.len() {
            return Err(invalid("Opus frames longer than their packet"));
        }
        let len = if self_delimited { at } else { data.len() };
        Ok(Self {
            toc,
            count,
            frames,
            len,
        })
    }

    /// The bytes of frame `index`.
    pub fn frame<'a>(&self, data: &'a [u8], index: usize) -> &'a [u8] {
        let (at, len) = self.frames.get(index).copied().unwrap_or_default();
        data.get(at..at + len).unwrap_or_default()
    }

    /// Samples at 48 kHz the packet decodes to.
    pub fn samples(&self) -> usize {
        self.count * self.toc.frame_samples()
    }
}

fn invalid(what: &'static str) -> Error {
    Error::Invalid { at: 0, what }
}

/// Reads the bytes after the table of contents.
struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn short(&self) -> Error {
        Error::Truncated { at: self.at as u64 }
    }

    fn byte(&mut self) -> Result<u8, Error> {
        let b = self.data.get(self.at).copied().ok_or(self.short())?;
        self.at += 1;
        Ok(b)
    }

    /// A frame length in one or two bytes (3.2.1), and how many bytes it took.
    fn size(&mut self) -> Result<(usize, usize), Error> {
        let first = usize::from(self.byte()?);
        if first < 252 {
            return Ok((first, 1));
        }
        let second = usize::from(self.byte()?);
        Ok((4 * second + first, 2))
    }
    /// Reads a code 3 packet's frame count byte, padding and frame lengths (3.2.5), into
    /// `sizes`; gives the count, whether the frames are of equal length, the bytes left and
    /// the last frame's length.
    fn code3(
        &mut self,
        toc: Toc,
        sizes: &mut [usize; MAX_FRAMES],
        self_delimited: bool,
        mut left: usize,
    ) -> Result<(usize, bool, usize, usize), Error> {
        let ch = self.byte()?;
        left -= 1;
        let count = usize::from(ch & 0x3f);
        if count == 0 || count * toc.frame_samples() > MAX_PACKET_SAMPLES {
            return Err(invalid("an Opus packet of no frames or over 120 ms"));
        }
        if ch & 0x40 != 0 {
            // Each padding length byte of 255 means 254 bytes and another length byte.
            loop {
                let p = self.byte()?;
                left = left.checked_sub(1).ok_or(self.short())?;
                let n = if p == 255 { 254 } else { usize::from(p) };
                left = left
                    .checked_sub(n)
                    .ok_or(invalid("Opus padding longer than its packet"))?;
                if p != 255 {
                    break;
                }
            }
        }
        let cbr = ch & 0x80 == 0;
        let mut last = left;
        if !cbr {
            for size in sizes.iter_mut().take(count - 1) {
                let (n, bytes) = self.size()?;
                left = left.checked_sub(bytes).ok_or(self.short())?;
                if n > left {
                    return Err(invalid("an Opus frame longer than its packet"));
                }
                *size = n;
                last = last
                    .checked_sub(bytes + n)
                    .ok_or(invalid("Opus frames longer than their packet"))?;
            }
        } else if !self_delimited {
            if !left.is_multiple_of(count) {
                return Err(invalid("equal Opus frames that don't divide their packet"));
            }
            last = left / count;
            sizes.iter_mut().take(count - 1).for_each(|s| *s = last);
        }
        Ok((count, cbr, left, last))
    }
}

#[cfg(test)]
mod tests;
