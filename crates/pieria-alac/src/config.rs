//! ALAC's setup data, the "magic cookie" (`ALACSpecificConfig`), as Apple's
//! `ALACMagicCookieDescription.txt` describes it: 24 bytes, big-endian, optionally followed by a
//! 24-byte channel layout (`ALACChannelLayoutInfo`). Matroska's codec private data is the cookie
//! itself; MP4's and QuickTime's `alac` atom holds a version and flags, then the cookie.

use pieria_core::Error;

/// The cookie's size without a channel layout.
const COOKIE: usize = 24;

/// The maximum run the cookie carries: unused, 255 as Apple's encoder writes it.
const MAX_RUN: u16 = 255;

/// The channel layout's size, and its identifier, `'chan'`.
const LAYOUT: usize = 24;
const CHAN: [u8; 4] = *b"chan";

/// The channel layout tags the description lists, one for each channel count from 1 to 8, each
/// `(n << 16) | channels`.
const LAYOUT_TAGS: [u32; 8] = [
    (100 << 16) | 1,
    (101 << 16) | 2,
    (113 << 16) | 3,
    (116 << 16) | 4,
    (120 << 16) | 5,
    (124 << 16) | 6,
    (142 << 16) | 7,
    (127 << 16) | 8,
];

/// An ALAC stream's setup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Config {
    /// Samples per channel in a frame that doesn't give its own count.
    pub frame_length: u32,
    /// The bit depth of the source: 16, 20, 24 or 32 from the encoders observed.
    pub bit_depth: u8,
    /// The entropy coder's history multiplier (`pb`; the encoders write 40).
    pub pb: u8,
    /// The entropy coder's initial history (`mb`; 10).
    pub mb: u8,
    /// The entropy coder's largest Rice parameter (`kb`; 14).
    pub kb: u8,
    /// How many channels, 1 to 8.
    pub channels: u8,
    /// The largest frame in bytes, or 0 if unknown.
    pub max_frame_bytes: u32,
    /// The average bit rate in bits per second, or 0 if unknown.
    pub average_bit_rate: u32,
    /// Samples per second.
    pub sample_rate: u32,
    /// The channel layout tag, if the cookie carries one.
    pub layout: Option<u32>,
}

impl Config {
    /// Reads a cookie, as Matroska's codec private data and CAF's `kuki` chunk hold it.
    pub fn parse(cookie: &[u8]) -> Result<Self, Error> {
        let Some((head, rest)) = cookie.split_first_chunk::<COOKIE>() else {
            return Err(Error::Truncated {
                at: cookie.len() as u64,
            });
        };
        let u32_at = |at: usize| {
            head.get(at..at + 4)
                .and_then(|b| b.try_into().ok())
                .map_or(0, u32::from_be_bytes)
        };
        let byte = |at: usize| head.get(at).copied().unwrap_or(0);
        // The description requires a compatible version of 0.
        if byte(4) != 0 {
            return Err(unsupported(4, "an ALAC version other than 0"));
        }
        let config = Self {
            frame_length: u32_at(0),
            bit_depth: byte(5),
            pb: byte(6),
            mb: byte(7),
            kb: byte(8),
            channels: byte(9),
            max_frame_bytes: u32_at(12),
            average_bit_rate: u32_at(16),
            sample_rate: u32_at(20),
            layout: layout(rest),
        };
        if !matches!(config.bit_depth, 16 | 20 | 24 | 32) {
            return Err(unsupported(
                5,
                "an ALAC bit depth other than 16, 20, 24 or 32",
            ));
        }
        if config.channels == 0 || config.frame_length == 0 || config.sample_rate == 0 {
            return Err(Error::Invalid {
                at: 0,
                what: "an ALAC cookie without channels, frame length or sample rate",
            });
        }
        // Neither encoder makes frames over 4,096 samples; a frame of 65,536 or more could hold
        // a run of zeros longer than the entropy coder was seen to code.
        if config.frame_length > 0xFFFF {
            return Err(unsupported(0, "ALAC frames over 65,535 samples"));
        }
        if config.channels > 8 {
            return Err(unsupported(9, "ALAC with more than 8 channels"));
        }
        Ok(config)
    }

    /// Reads the body of MP4's or QuickTime's `alac` atom: a version and flags, then the cookie.
    pub fn from_atom(body: &[u8]) -> Result<Self, Error> {
        match body.split_first_chunk::<4>() {
            Some(([0, ..], cookie)) => Self::parse(cookie),
            Some(_) => Err(unsupported(0, "an ALAC atom version other than 0")),
            None => Err(Error::Truncated {
                at: body.len() as u64,
            }),
        }
    }

    /// The cookie's 24 bytes, as Matroska's codec private data and CAF's `kuki` chunk hold
    /// it, without a channel layout. The description's maximum run, which neither decoder
    /// observed reads, is 255, as Apple's encoder writes it.
    pub fn cookie(&self) -> [u8; COOKIE] {
        let mut out = [0u8; COOKIE];
        let fields: [(usize, &[u8]); 10] = [
            (0, &self.frame_length.to_be_bytes()),
            (5, &[self.bit_depth]),
            (6, &[self.pb]),
            (7, &[self.mb]),
            (8, &[self.kb]),
            (9, &[self.channels]),
            (10, &MAX_RUN.to_be_bytes()),
            (12, &self.max_frame_bytes.to_be_bytes()),
            (16, &self.average_bit_rate.to_be_bytes()),
            (20, &self.sample_rate.to_be_bytes()),
        ];
        for (at, bytes) in fields {
            if let Some(to) = out.get_mut(at..at + bytes.len()) {
                to.copy_from_slice(bytes);
            }
        }
        out
    }

    /// The body of MP4's `alac` atom: version and flags, all 0, then the cookie.
    pub fn atom(&self) -> [u8; COOKIE + 4] {
        let mut out = [0u8; COOKIE + 4];
        if let Some(to) = out.get_mut(4..) {
            to.copy_from_slice(&self.cookie());
        }
        out
    }

    /// Whether the channels are in the order the description gives for their count: when the
    /// cookie carries no layout (the description's default for 1 and 2 channels, and what the
    /// encoders observed write for more), or carries the layout the description lists for the
    /// count.
    pub fn default_order(&self) -> bool {
        self.layout.is_none_or(|tag| {
            LAYOUT_TAGS.get(usize::from(self.channels).wrapping_sub(1)) == Some(&tag)
        })
    }
}

/// The channel layout tag after a cookie, if a whole layout follows it.
fn layout(rest: &[u8]) -> Option<u32> {
    let info = rest.get(..LAYOUT)?;
    let word = |at: usize| {
        info.get(at..at + 4)
            .and_then(|b| b.try_into().ok())
            .map(u32::from_be_bytes)
    };
    if word(0)? as usize != LAYOUT || info.get(4..8)? != CHAN {
        return None;
    }
    word(12)
}

fn unsupported(at: u64, what: &'static str) -> Error {
    Error::Unsupported { at, what }
}

#[cfg(test)]
mod tests;
