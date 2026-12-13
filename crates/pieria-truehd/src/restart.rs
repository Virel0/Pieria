//! A restart header, as Dolby's bitstream description (2018, sections 3.3 and 4.7) lays it
//! out, with its CRC checked. What the fields do was learned from the MLP patent US 6,611,212
//! (the dither seed, the channel assignment) and by observation
//! (`docs/observations/truehd-decoding.md`).

use pieria_bits::BitReader;
use pieria_core::Error;

use crate::check;

/// The restart sync word of substreams whose matrices take two dither channels.
pub(crate) const SYNC_DITHER: u16 = 0x31EA;
/// The restart sync word of substreams whose matrices take a noise shift instead.
pub(crate) const SYNC_NOISE: u16 = 0x31EB;

/// The most channels a substream's matrix may number, from the 4-bit fields that give them.
pub(crate) const MAX_CHANNELS: usize = 16;

/// What a restart header says.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Restart {
    /// Whether the substream's matrices take two dither channels (sync word 0x31EA) or a noise
    /// shift (0x31EB).
    pub(crate) dither: bool,
    /// The first channel the substream codes.
    pub(crate) min_channel: usize,
    /// The last channel the substream codes.
    pub(crate) max_channel: usize,
    /// The last channel of the substream's matrix.
    pub(crate) max_matrix_channel: usize,
    /// How far the dither channels' values are shifted up.
    pub(crate) dither_shift: u32,
    /// The 23-bit seed of the dither or noise generator.
    pub(crate) seed: u32,
    /// The lossless check of the samples since the previous restart.
    pub(crate) lossless_check: u8,
    /// For each matrix channel, the place in the presentation's channel order it goes to.
    pub(crate) assignment: [u8; MAX_CHANNELS],
}

/// Reads a restart header from bit `at` of `data`, after the two flags that announce it, and
/// says where it ends. A failed CRC is an error; after it, so that damage reads as damage, a
/// sync word other than 0x31EA and 0x31EB, channels of a form not observed, an assignment that
/// isn't a permutation, and the extra error protection (never observed).
pub(crate) fn read_restart(data: &[u8], at: u64) -> Result<(Restart, u64), Error> {
    let mut r = BitReader::new(data);
    r.skip_bits(at)?;
    let sync = r.read_bits(14)? as u16;
    let _output_timing = r.read_bits(16)?;
    let min_channel = r.read_bits(4)? as usize;
    let max_channel = r.read_bits(4)? as usize;
    let max_matrix_channel = r.read_bits(4)? as usize;
    let dither_shift = r.read_bits(4)? as u32;
    let seed = r.read_bits(23)? as u32;
    // The largest output shift, and the most bits a sample and its LSBs take: the stream's own
    // description of itself, which decoding doesn't need.
    r.skip_bits(4 + 5 + 5 + 5)?;
    let error_protect = r.read_bit()?;
    let lossless_check = r.read_bits(8)? as u8;
    let _reserved = r.read_bits(16)?;
    let mut places = [0u8; MAX_CHANNELS];
    for place in places.iter_mut().take(max_matrix_channel + 1) {
        *place = r.read_bits(6)? as u8;
    }
    let end = r.position();
    let stored = r.read_bits(8)? as u8;
    if check::restart_crc(data, at, end) != stored {
        return Err(invalid("a TrueHD restart header whose CRC fails"));
    }
    let dither = match sync {
        SYNC_DITHER => true,
        SYNC_NOISE => false,
        _ => return Err(unsupported("a TrueHD substream of a kind not decoded")),
    };
    if error_protect {
        return Err(unsupported(
            "TrueHD's extra error protection, never observed",
        ));
    }
    if min_channel > max_channel || max_channel != max_matrix_channel {
        // A matrix wider than the coded channels (noise channels) was never observed.
        return Err(unsupported(
            "a TrueHD substream whose channels weren't observed",
        ));
    }
    let mut seen = 0u32;
    for &place in places.iter().take(max_matrix_channel + 1) {
        if usize::from(place) > max_matrix_channel || seen & (1 << place) != 0 {
            return Err(invalid(
                "a TrueHD channel assignment that isn't a permutation",
            ));
        }
        seen |= 1 << place;
    }
    let restart = Restart {
        dither,
        min_channel,
        max_channel,
        max_matrix_channel,
        dither_shift,
        seed,
        lossless_check,
        assignment: places,
    };
    Ok((restart, r.position()))
}

fn unsupported(what: &'static str) -> Error {
    Error::Unsupported { at: 0, what }
}

fn invalid(what: &'static str) -> Error {
    Error::Invalid { at: 0, what }
}
