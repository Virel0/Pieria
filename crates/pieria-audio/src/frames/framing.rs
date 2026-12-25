//! Where frames that say their own length end, by their headers alone: for counting those that
//! don't decode.

use pieria_headers::ac3::SyncFrame;

use super::Frames;

/// The fewest bytes a frame takes: less is padding.
pub(crate) const LEAST: usize = 24;

/// How a stream's frames start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Framing {
    Mpeg,
    Ac3,
    Dts,
    Adts,
}

impl Framing {
    /// The length the header `data` starts with gives its frame. None for E-AC-3, whose frames may
    /// be several to the same time.
    pub(crate) fn length(self, data: &[u8]) -> Option<usize> {
        let length = match self {
            Self::Mpeg => pieria_mp3::Header::parse(data).ok()?.frame_length(),
            Self::Ac3 => match pieria_headers::ac3::parse_syncframe(data).ok()? {
                SyncFrame::Ac3(frame) => frame.size,
                SyncFrame::Eac3(_) => return None,
            },
            Self::Dts => pieria_headers::dts::parse_core(data).ok()?.size,
            Self::Adts => pieria_headers::aac::parse_adts(data).ok()?.frame_length,
        };
        (length >= LEAST).then_some(length)
    }

    /// The length of the frame `data` starts with, where it's sure to be one: another starts
    /// right after it, or it's `expected` there, right after the last.
    pub(super) fn sure(self, data: &[u8], expected: bool) -> Option<usize> {
        let length = self.length(data)?;
        let next = data.get(length..).and_then(|next| self.length(next));
        (expected || next.is_some()).then_some(length)
    }
}

impl Frames {
    /// How its frames start, where they say where they end, so that a writer may cut them
    /// anywhere: AAC's do in ADTS alone.
    pub(crate) fn framing(&self) -> Option<Framing> {
        match self {
            Self::Ac3(..) => Some(Framing::Ac3),
            Self::Dts(..) => Some(Framing::Dts),
            Self::Mp3(..) => Some(Framing::Mpeg),
            Self::Aac(frames) if frames.adts => Some(Framing::Adts),
            _ => None,
        }
    }

    /// Whether `data`, of a stream of frames with a length or of raw AAC, is one frame.
    pub(crate) fn hold_one(&mut self, data: &[u8]) -> bool {
        if let Some(framing) = self.framing() {
            let own = framing.length(data);
            return own.is_some_and(|own| data.len().abs_diff(own) < LEAST);
        }
        match self {
            Self::Aac(frames) => frames
                .decoder
                .as_mut()
                .is_some_and(|d| d.decode(data).is_ok() && raw_taken(d, data) == data.len()),
            _ => false,
        }
    }
}

/// The bytes of `data` the raw AAC frame just decoded took, with padding after it.
pub(super) fn raw_taken(decoder: &pieria_aac::Decoder, data: &[u8]) -> usize {
    let taken = decoder.taken();
    let rest = data.get(taken..).unwrap_or_default();
    // No frame is shorter: a channel's element alone takes more.
    let padding = rest.len() < 4 || rest.iter().all(|&b| b == 0);
    if padding { data.len() } else { taken }
}

/// What was stepped over since the last frame that decoded.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Skipped {
    pub(crate) bytes: usize,
    /// The frames in it, by the headers they still have, and the bytes of none of those.
    pub(crate) frames: u64,
    pub(crate) loose: usize,
    /// What's still to come of the last of those frames.
    within: usize,
}

impl Skipped {
    /// Steps over `over` bytes of `data`, of a stream of `framing`.
    pub(crate) fn step(&mut self, framing: Option<Framing>, data: &[u8], over: usize) {
        self.bytes = self.bytes.saturating_add(over);
        if self.within == 0 {
            let expected = self.loose == 0;
            match framing.and_then(|f| f.sure(data, expected)) {
                Some(length) => {
                    self.within = length;
                    self.frames += 1;
                }
                None => self.loose = self.loose.saturating_add(over),
            }
        }
        self.within = self.within.saturating_sub(over);
    }
}
