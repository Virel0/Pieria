//! The extensions that add channels to the core (ETSI TS 102 114, clause 6): XCH, a centre
//! surround channel after the core's audio in its frame (6.4), and XXCH, up to four sets of
//! channels beyond 5.1, in the core frame or a DTS-HD extension substream (6.5). Their channels
//! are coded as the core codes its own, so their subframes go through [`crate::subframe`]; what
//! this module reads is where they are, their headers, which speakers they feed and how the
//! encoder mixed them into the core's channels.

use pieria_core::Error;
use pieria_headers::dts_uhd::channel::{C, CS, L, LFE1, LS, LSS, R, RS, RSS};

use crate::bits::Bits;
use crate::header::{CHANNELS, Header};
use crate::xll::downmix::{DOWNMIX, INVERSE};

/// The sync words of XCH, XXCH and X96 (6.4.2, 6.5.2, 6.2.4).
pub(crate) const XCH_SYNC: u32 = 0x5A5A_5A5A;
pub(crate) const XXCH_SYNC: u32 = 0x4700_4A03;
pub(crate) const X96_SYNC: u32 = 0x1D95_F262;

/// The centre surround's speaker bit, which XCH adds.
pub(crate) const CS_SPEAKER: u32 = CS;

/// The most channel sets an XXCH frame has (`nuNumChSetsInXXCh`, 2 bits).
pub(crate) const MAX_SETS: usize = 4;
/// The most speakers a downmix of one channel can name: a mask of up to 32 bits.
const MASK_BITS: usize = 32;

/// How the encoder mixed a channel set's channels into the channels before them, to be undone
/// once they are decoded: each output channel before them was scaled down, and each of the
/// set's channels added into the speakers its mask names, times their coefficients.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Downmix {
    /// What every channel before the set is multiplied by to scale it back up.
    pub(crate) up: f32,
    /// For each of the set's channels, the speakers it was mixed into and how much of it.
    pub(crate) into: [Vec<(u32, f32)>; CHANNELS],
}

/// A set of channels an extension adds.
#[derive(Debug, Clone)]
pub(crate) struct ChannelSet {
    /// Its channels' coding, as the core's header gives the core's.
    pub(crate) header: Header,
    /// The speaker each channel feeds, as table 6-22 bits.
    pub(crate) speakers: [u32; CHANNELS],
    /// The downmix the encoder embedded, if it did.
    pub(crate) downmix: Option<Downmix>,
    /// Whether the set stands in, silent, for damaged data: its channels come out as zeros and
    /// their filter banks are left as they were.
    pub(crate) silent: bool,
}

/// The 32-bit word of `data` at byte `at`.
pub(crate) fn word_at(data: &[u8], at: usize) -> Option<u32> {
    let bytes = data.get(at..)?.first_chunk::<4>()?;
    Some(u32::from_be_bytes(*bytes))
}

/// Finds `sync` in `frame` at a 32-bit boundary from byte `from` on, where `fits` agrees that
/// it starts the extension: a sync word alone may be a chance pattern in the audio.
pub(crate) fn find(
    frame: &[u8],
    from: usize,
    sync: u32,
    fits: impl Fn(usize) -> bool,
) -> Option<usize> {
    let start = from.next_multiple_of(4);
    (start..frame.len().saturating_sub(3))
        .step_by(4)
        .find(|&at| word_at(frame, at) == Some(sync) && fits(at))
}

/// Whether the XCH sync word at byte `at` of a core frame is one: `XChFSIZE`, or one more,
/// is the distance from it to the frame's end (6.4.2).
pub(crate) fn xch_fits(frame: &[u8], at: usize) -> bool {
    let size = word_at(frame, at + 4).map_or(0, |w| (w >> 22) as usize);
    let distance = frame.len() - at;
    distance == size + 1 || distance == size
}

/// Whether the 16-bit CRC that ends the `size` bytes of `data` from `at` checks, over all of
/// them but `skip` at the start (annex B, as the XLL headers' are taken).
pub(crate) fn crc_checks(data: &[u8], at: usize, skip: usize, size: usize) -> bool {
    data.get(at + skip..at + size)
        .is_some_and(|covered| crate::xll::crc16(covered) == 0)
}

/// Reads the XCH frame and audio headers (tables 6-17 and 6-18) of the extension at byte `at`
/// of `frame`, the core frame `core` heads, and gives its one channel set with a reader at its
/// first subframe. XCH adds the centre surround channel and the core carries it mixed into its
/// surrounds at −3 dB (6.4.1); XCH with more channels, or over a core without both
/// surrounds, isn't decoded.
pub(crate) fn xch<'a>(
    core: &Header,
    frame: &'a [u8],
    at: usize,
    coefficient: f32,
) -> Result<(ChannelSet, Bits<'a>), Error> {
    let mut r = Bits::new(frame);
    r.skip(8 * at + 32 + 10 + 4)?; // XChSYNC, XChFSIZE, AMODE
    let channels = r.read(3)? as usize + 1;
    if channels != 1 || !matches!(core.core.amode, 8 | 9) {
        return Err(r.unsupported("DTS XCH other than one channel over a core with surrounds"));
    }
    let mut header = core.extension(channels);
    header.coding(&mut r)?;
    if header.crc_present {
        r.skip(16)?; // AHCRC
    }
    // The core header says whether the surrounds carry the channel (`PCMR`, table 5-17).
    let downmix = core.core.es.then(|| Downmix {
        up: 1.0,
        into: [
            vec![(LS, coefficient), (RS, coefficient)],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        ],
    });
    let set = ChannelSet {
        header,
        speakers: [CS, 0, 0, 0, 0],
        downmix,
        silent: false,
    };
    Ok((set, r))
}

/// What an XXCH frame header says (table 6-21).
#[derive(Debug, Clone)]
pub(crate) struct Xxch {
    /// Where each channel set starts and its bytes, from the sync word's frame.
    pub(crate) sets: Vec<(usize, usize)>,
    /// Whether each set header ends in a CRC word.
    crc: bool,
    /// The bits of the speaker masks.
    mask_bits: u32,
    /// The speakers the core's channels feed (`nuCoreSpkrActivityMask`).
    pub(crate) core_speakers: u32,
}

/// Reads the XXCH frame header at byte `at` of `data`, which holds the whole extension, and
/// checks its CRC.
pub(crate) fn xxch(data: &[u8], at: usize) -> Result<Xxch, Error> {
    let mut r = Bits::new(data);
    r.skip(8 * at + 32)?;
    let size = r.read(6)? as usize + 1;
    let crc = r.flag()?;
    let mask_bits = r.read(5)? + 1;
    let count = r.read(2)? as usize + 1;
    let mut sets = Vec::with_capacity(MAX_SETS);
    let mut start = at + size;
    for _ in 0..count {
        let bytes = r.read(14)? as usize + 1;
        sets.push((start, bytes));
        start += bytes;
    }
    let core_speakers = r.read(mask_bits)?;
    if !crc_checks(data, at, 4, size) {
        return Err(r.invalid("a DTS XXCH header whose CRC doesn't match"));
    }
    if start > data.len() {
        return Err(r.invalid("DTS XXCH channel sets past their extension"));
    }
    Ok(Xxch {
        sets,
        crc,
        mask_bits,
        core_speakers,
    })
}

impl Xxch {
    /// Reads the header of channel set `index` (table 6-23), in the frame `core` heads, and
    /// gives the set with a reader at its first subframe.
    pub(crate) fn set<'a>(
        &self,
        data: &'a [u8],
        index: usize,
        core: &Header,
    ) -> Result<(ChannelSet, Bits<'a>), Error> {
        let &(start, bytes) = self.sets.get(index).ok_or(Error::Invalid {
            at: 0,
            what: "a DTS XXCH channel set its header doesn't have",
        })?;
        let set = data.get(start..start + bytes).ok_or(Error::Truncated {
            at: data.len() as u64,
        })?;
        let mut r = Bits::new(set);
        let size = r.read(7)? as usize + 1;
        let channels = r.read(3)? as usize + 1;
        let mask = r.read(self.mask_bits.saturating_sub(6))? << 6;
        // ffmpeg's decoder refuses larger sets as not implemented, so there is nothing to
        // check one against (`docs/observations/dts-extensions.md`).
        if channels > 2 {
            return Err(r.unsupported("a DTS XXCH channel set of more than two channels"));
        }
        if mask.count_ones() as usize != channels {
            return Err(r.invalid("a DTS XXCH channel set whose speakers aren't its channels"));
        }
        let mut speakers = [0; CHANNELS];
        let bits = (0..32).map(|b| 1u32 << b).filter(|b| mask & b != 0);
        for (s, bit) in speakers.iter_mut().zip(bits) {
            *s = bit;
        }
        let downmix = if r.flag()? {
            self.downmix(&mut r, channels)?
        } else {
            None
        };
        let mut header = core.extension(channels);
        header.coding(&mut r)?;
        if size > set.len() || (self.crc && !crc_checks(set, 0, 0, size)) {
            return Err(r.invalid("a DTS XXCH channel set header whose CRC doesn't match"));
        }
        // ffmpeg's decoder copies a joint intensity source other than the set's channel
        // `JOINX` names, and which one wasn't learned (`docs/observations/dts-extensions.md`).
        if header.joint.iter().any(Option::is_some) {
            return Err(r.unsupported("joint intensity in a DTS XXCH channel set"));
        }
        let mut r = Bits::new(set);
        r.skip(8 * size)?;
        let set = ChannelSet {
            header,
            speakers,
            downmix,
            silent: false,
        };
        Ok((set, r))
    }

    /// Reads a channel set's downmix fields after `bDownMixCoeffCodeEmbedded`: the downmix
    /// itself if the encoder embedded it.
    fn downmix(&self, r: &mut Bits<'_>, channels: usize) -> Result<Option<Downmix>, Error> {
        let embedded = r.flag()?;
        let up = downmix_inverse(r.read(6)?)?;
        let mut masks = [0u32; CHANNELS];
        for m in masks.iter_mut().take(channels) {
            *m = r.read(self.mask_bits)?;
        }
        let mut into: [Vec<(u32, f32)>; CHANNELS] = Default::default();
        for (list, &m) in into.iter_mut().zip(&masks).take(channels) {
            for bit in (0..MASK_BITS).map(|b| 1u32 << b).filter(|b| m & b != 0) {
                list.push((bit, downmix_coefficient(r.read(7)?)?));
            }
        }
        Ok(embedded.then_some(Downmix { up, into }))
    }
}

/// The index into D.11's tables of a 6-bit downmix code of XXCH: four steps of 0.125 dB each,
/// code 61 at 0 dB (`docs/observations/dts-extensions.md`).
fn downmix_index(code: u32) -> Option<usize> {
    usize::try_from(code & 0x3F)
        .ok()?
        .checked_sub(1)
        .map(|c| 4 * c)
}

/// The inverse of an XXCH channel set's downmix scale, `nDmixScaleFactor`, from its 6-bit code:
/// what the channels before the set are multiplied by to undo it, from D.11's `InvDmixTbl`.
pub(crate) fn downmix_inverse(code: u32) -> Result<f32, Error> {
    let value = downmix_index(code)
        .and_then(|i| i.checked_sub(40))
        .and_then(|i| INVERSE.get(i))
        .ok_or(invalid("a DTS XXCH downmix scale past its table"))?;
    Ok(*value as f32 / 65536.0)
}

/// An XXCH downmix coefficient from its 7-bit code: a sign, set for positive, and a 6-bit code
/// into D.11's `DmixTable`; 0 for none.
pub(crate) fn downmix_coefficient(code: u32) -> Result<f32, Error> {
    if code & 0x3F == 0 {
        return Ok(0.0);
    }
    let value = downmix_index(code)
        .and_then(|i| DOWNMIX.get(i))
        .ok_or(invalid("a DTS XXCH downmix coefficient past its table"))?;
    let value = *value as f32 / 32768.0;
    Ok(if code & 0x40 != 0 { value } else { -value })
}

/// An error for a field past its table.
fn invalid(what: &'static str) -> Error {
    Error::Invalid { at: 0, what }
}

/// The speaker each of the core's primary channels feeds, in the order it codes them, then its
/// LFE channel's: by `AMODE` (table 5-4), unless an XXCH header's `nuCoreSpkrActivityMask`
/// names as many, in which case the coded channels take its speakers in turn (6.5.2's example
/// codes the side surrounds as the core's surrounds).
pub(crate) fn core_speakers(amode: u8, lfe: bool, activity: Option<u32>) -> Vec<u32> {
    let coded: &[u32] = match amode {
        0 => &[C],
        1..=4 => &[L, R],
        5 => &[C, L, R],
        6 => &[L, R, CS],
        7 => &[C, L, R, CS],
        8 => &[L, R, LS, RS],
        _ => &[C, L, R, LS, RS],
    };
    let mut out = coded.to_vec();
    if let Some(mask) = activity.map(|m| m & !LFE1)
        && mask.count_ones() as usize == coded.len()
    {
        let bits = (0..32).map(|b| 1u32 << b).filter(|b| mask & b != 0);
        for (s, bit) in out.iter_mut().zip(bits) {
            *s = bit;
        }
    }
    if lfe {
        out.push(LFE1);
    }
    out
}

/// Whether ffmpeg's decoder decodes the layout XXCH gives a frame as this decoder does, so that
/// the output can be checked against it (`docs/observations/dts-extensions.md`): one channel
/// set; an XXCH header that names the core's own speakers, those of `AMODE` `amode` and the LFE
/// channel if `lfe`, either surround as itself or as the side surround (Lss, Rss); and no set
/// speaker that ffmpeg takes for a core channel's, Lss or Rss beside the core's Ls or Rs. A frame
/// without XXCH, whose `activity` is `None`, passes.
pub(crate) fn checked_layout(
    amode: u8,
    lfe: bool,
    activity: Option<u32>,
    sets: &[ChannelSet],
) -> bool {
    let Some(mask) = activity else {
        return true;
    };
    let mut named = core_speakers(amode, lfe, None)
        .iter()
        .fold(0, |named, &s| named | s);
    for (surround, side) in [(LS, LSS), (RS, RSS)] {
        if mask & side != 0 && named & surround != 0 {
            named = named & !surround | side;
        }
    }
    let folded = sets
        .iter()
        .flat_map(|s| s.speakers.iter().take(s.header.channels))
        .any(|&s| (s == LSS && named & LS != 0) || (s == RSS && named & RS != 0));
    sets.len() <= 1 && mask == named && !folded
}

#[cfg(test)]
mod tests;
