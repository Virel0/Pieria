//! What a PCM file's header says: how its samples are stored, how many channels there are and
//! which speakers they feed, and where the samples are.

use pieria_headers::dts_uhd::channel::{
    C, CH, CHR, CS, L, LC, LFE1, LH, LHR, LS, LSR, LSS, OH, R, RC, RH, RHR, RS, RSR, RSS,
};

/// Which kind of file it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Container {
    /// A RIFF `WAVE` file.
    Wave,
    /// An RF64 file (EBU Tech 3306): WAV with 64-bit sizes in a `ds64` chunk.
    Rf64,
    /// A BW64 file (ITU-R BS.2088): the same layout under its own name.
    Bw64,
    /// An AIFF file (Apple's AIFF 1.3).
    Aiff,
    /// An AIFF-C file (Apple's AIFF-C draft of 1991).
    AiffC,
}

/// How each sample is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    /// Unsigned 8-bit integers, where 128 is silence: WAV's 8-bit PCM. Given as signed `i32`s,
    /// 128 taken off.
    Unsigned8,
    /// Signed integers, two's complement, of 1 to 4 bytes.
    Signed {
        /// Bytes per sample.
        bytes: u8,
        /// Whether the most significant byte comes first.
        big_endian: bool,
    },
    /// IEEE 754 floats of 4 or 8 bytes. Given as `f32`.
    Float {
        /// Bytes per sample.
        bytes: u8,
        /// Whether the most significant byte comes first.
        big_endian: bool,
    },
}

impl Encoding {
    /// Bytes per sample.
    pub fn bytes(self) -> u8 {
        match self {
            Self::Unsigned8 => 1,
            Self::Signed { bytes, .. } | Self::Float { bytes, .. } => bytes,
        }
    }

    /// Whether samples come as floats.
    pub fn is_float(self) -> bool {
        matches!(self, Self::Float { .. })
    }
}

/// What a PCM file holds, from its header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PcmFile {
    /// Which kind of file.
    pub container: Container,
    /// Samples per second, 1 or more.
    pub sample_rate: u32,
    /// Channels, 1 to 255.
    pub channels: u8,
    /// How each sample is stored.
    pub encoding: Encoding,
    /// How many of each integer sample's bits, from the top, carry the signal, as the header
    /// says: 20 for 20-bit audio stored in 3 bytes. The lower bits should be zero; samples are
    /// given whole, at the stored width. For floats, the stored width.
    pub valid_bits: u8,
    /// Which speakers the channels feed, as a `pieria_probe::speakers` mask, where the file
    /// says.
    pub speakers: Option<u32>,
    /// The speaker each channel feeds, in the file's order, as one bit of `speakers` each, or 0
    /// for a channel whose speaker isn't given; empty when `speakers` is `None`.
    pub order: Vec<u32>,
    /// Where the first sample starts, in bytes from the start of the file.
    pub data_at: u64,
    /// Samples per channel: the whole frames the file holds, or fewer if its header says so.
    pub frames: u64,
}

impl PcmFile {
    /// Bytes per frame: one sample of every channel.
    pub fn frame_bytes(&self) -> usize {
        usize::from(self.channels) * usize::from(self.encoding.bytes())
    }
}

/// The speakers of a WAV channel mask (`dwChannelMask` of `WAVEFORMATEXTENSIBLE`), in their
/// order. Its back pair is the rear surrounds where side ones come too, else the surrounds, and
/// its side pair the side surrounds where back ones come too, as `pieria_probe` maps FLAC's.
/// Top speakers are the heights. Bits past the 18 defined give no speaker.
const WAVE_SPEAKERS: [u32; 18] = [
    L, R, C, LFE1, LS, RS, LC, RC, CS, LS, RS, OH, LH, CH, RH, LHR, CHR, RHR,
];

/// The bits of a WAV mask for the back and side pairs.
const WAVE_BACK: u32 = 0x30;
const WAVE_SIDE: u32 = 0x600;

/// The speaker of each of `channels` channels a WAV channel mask assigns, in order; `None` for
/// a mask of 0, which assigns none.
pub(crate) fn wave_order(mask: u32, channels: u8) -> Option<Vec<u32>> {
    if mask == 0 {
        return None;
    }
    let both = mask & WAVE_BACK != 0 && mask & WAVE_SIDE != 0;
    let mut order: Vec<u32> = (0..32u32)
        .filter(|bit| mask & (1 << bit) != 0)
        .map(|bit| match (bit, both) {
            (4, true) => LSR,
            (5, true) => RSR,
            (9, true) => LSS,
            (10, true) => RSS,
            _ => WAVE_SPEAKERS.get(bit as usize).copied().unwrap_or(0),
        })
        .take(usize::from(channels))
        .collect();
    order.resize(usize::from(channels), 0);
    Some(order)
}

/// The speakers of a file with no mask, where its specification says: WAV's and AIFF's mono
/// and stereo, and AIFF 1.3's three channels (left, right, centre). AIFF's four and six channel
/// layouts are left out, as the specification gives two readings of four channels and writers
/// don't follow its six.
pub(crate) fn default_order(channels: u8, aiff: bool) -> Option<Vec<u32>> {
    match (channels, aiff) {
        (1, _) => Some(vec![C]),
        (2, _) => Some(vec![L, R]),
        (3, true) => Some(vec![L, R, C]),
        _ => None,
    }
}

/// The mask of an order of speakers.
pub(crate) fn mask_of(order: &[u32]) -> u32 {
    order.iter().fold(0, |mask, speaker| mask | speaker)
}

#[cfg(test)]
mod tests;
