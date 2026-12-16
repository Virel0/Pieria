//! The 96 kHz frequency extension, X96 (ETSI TS 102 114, 6.2): residual subband samples in 64
//! bands at twice the core's rate, for the core's channels in the core frame
//! (`DTS_BCCORE_X96`), or in up to four channel sets in a DTS-HD substream
//! (`DTS_EXSUB_STREAM_X96`), the first for the core's channels and the rest for XXCH's sets.
//! The core's subband samples are added to the lower 32 bands of the residual, and the sum goes
//! through the 64-band filter bank (`crate::filter64`).

use pieria_core::Error;

use crate::bits::Bits;
use crate::extension::crc_checks;
use crate::header::{CHANNELS, Header};

mod subframe;

pub(crate) use subframe::{Bands, History, decode, keep};

/// The most channel sets an X96 frame in a substream has (`nNumChSetsInX96`, 2 bits).
pub(crate) const MAX_SETS: usize = 4;
/// Bit allocation indexes with a code book selector: `ABITS96` 2 to 11 (table 6-8).
const SELECTED: usize = 10;

/// What an X96 frame header says (tables 6-1 and 6-3).
#[derive(Debug, Clone)]
pub(crate) struct Frame {
    /// The encoder's revision, `REVNO`.
    revision: u32,
    /// Whether each channel set header ends in a CRC word; `None` in a core frame, whose one
    /// set header has none of its own.
    crc: Option<bool>,
    /// Each channel set's first byte from the sync word's frame, its bytes, and its channels.
    pub(crate) sets: Vec<(usize, usize, usize)>,
}

/// What an X96 channel set header says (table 6-4).
#[derive(Debug, Clone)]
pub(crate) struct Set {
    /// Its channels.
    pub(crate) channels: usize,
    /// Whether quantizers past `ABITS96` 7 are used (`HIGHRESFLAG96K`).
    highres: bool,
    /// The first coded subband, `nSBS96`, and each channel's end, `anSBE96`.
    pub(crate) start: usize,
    pub(crate) end: [usize; CHANNELS],
    /// Each channel's joint intensity source, `JOINX96` − 1, if it has one.
    joint: [Option<usize>; CHANNELS],
    /// Each channel's scale factor and bit allocation code book selectors.
    shuff: [u8; CHANNELS],
    bhuff: [u8; CHANNELS],
    /// Each channel's sample code book selector, `SEL96`, for `ABITS96` 2 to 11.
    sel: [[u8; SELECTED]; CHANNELS],
}

/// Reads the header of the X96 frame whose sync word is at byte `at` of `data`, a DTS-HD
/// substream's X96 data, and checks its CRC (table 6-3).
pub(crate) fn substream(data: &[u8], at: usize) -> Result<Frame, Error> {
    let mut r = Bits::new(data);
    r.skip(8 * at + 32)?;
    let size = r.read(6)? as usize + 1;
    let revision = r.read(4)?;
    let crc = r.flag()?;
    let count = r.read(2)? as usize + 1;
    let mut sizes = [0usize; MAX_SETS];
    for s in sizes.iter_mut().take(count) {
        *s = r.read(12)? as usize + 1;
    }
    let mut sets = Vec::with_capacity(count);
    let mut start = at + size;
    for &bytes in sizes.iter().take(count) {
        let channels = r.read(3)? as usize + 1;
        sets.push((start, bytes, channels));
        start += bytes;
    }
    if !crc_checks(data, at, 4, size) {
        return Err(r.invalid("a DTS X96 header whose CRC doesn't match"));
    }
    if start > data.len() {
        return Err(r.invalid("DTS X96 channel sets past their extension"));
    }
    supported(&r, revision)?;
    Ok(Frame {
        revision,
        crc: Some(crc),
        sets,
    })
}

/// Whether the X96 sync word at byte `at` of a core frame is one: `FSIZE96` is the distance
/// from it to the frame's end (6.2.4.2).
pub(crate) fn core_fits(frame: &[u8], at: usize) -> bool {
    let size = crate::extension::word_at(frame, at + 4).map_or(0, |w| (w >> 20) as usize + 1);
    frame.len() - at == size
}

/// Reads the header of the X96 frame whose sync word is at byte `at` of the core frame `frame`
/// (table 6-1), of the core's `channels` primary channels, and gives a reader at its channel set
/// header.
pub(crate) fn core<'a>(
    frame: &'a [u8],
    at: usize,
    channels: usize,
) -> Result<(Frame, Bits<'a>), Error> {
    let mut r = Bits::new(frame);
    r.skip(8 * at + 32 + 12)?;
    let revision = r.read(4)?;
    supported(&r, revision)?;
    let x96 = Frame {
        revision,
        crc: None,
        sets: vec![(at, frame.len() - at, channels)],
    };
    Ok((x96, r))
}

/// Refuses the revisions 6.2.4.2 says a decoder may ignore, and those it reserves.
fn supported(r: &Bits<'_>, revision: u32) -> Result<(), Error> {
    if revision == 0 || revision > 8 {
        return Err(r.unsupported("a DTS X96 encoder revision this decoder doesn't decode"));
    }
    Ok(())
}

impl Frame {
    /// Reads the header of channel set `index` of the X96 data in `data`, the core frame `core`
    /// heads; gives the set with a reader at its first subframe. `r` is the reader the core
    /// frame's X96 header left, which its one set header follows.
    pub(crate) fn set<'a>(
        &self,
        data: &'a [u8],
        index: usize,
        core: &Header,
        r: Option<Bits<'a>>,
    ) -> Result<(Set, Bits<'a>), Error> {
        let &(start, bytes, channels) = self.sets.get(index).ok_or(Error::Invalid {
            at: 0,
            what: "a DTS X96 channel set its header doesn't have",
        })?;
        if channels > CHANNELS {
            return Err(Error::Unsupported {
                at: 0,
                what: "a DTS X96 channel set of more than five channels",
            });
        }
        let Some(crc) = self.crc else {
            let mut r = r.ok_or(Error::Invalid {
                at: 0,
                what: "a DTS X96 channel set without its header",
            })?;
            let set = self.fields(&mut r, index, channels)?;
            if core.crc_present {
                r.skip(16)?; // AHCRC96
            }
            return Ok((set, r));
        };
        let data = data.get(start..start + bytes).ok_or(Error::Truncated {
            at: data.len() as u64,
        })?;
        let mut r = Bits::new(data);
        let size = r.read(7)? as usize + 1;
        let set = self.fields(&mut r, index, channels)?;
        if size > data.len() || (crc && !crc_checks(data, 0, 0, size)) {
            return Err(r.invalid("a DTS X96 channel set header whose CRC doesn't match"));
        }
        let mut r = Bits::new(data);
        r.skip(8 * size)?;
        Ok((set, r))
    }

    /// Reads the fields of set `index`'s header from `HIGHRESFLAG96K` to `SEL96`.
    fn fields(&self, r: &mut Bits<'_>, index: usize, channels: usize) -> Result<Set, Error> {
        let highres = r.flag()?;
        let start = if self.revision < 8 {
            let start = r.read(5)? as usize;
            if start > 27 {
                return Err(r.invalid("a DTS X96 first subband past 27"));
            }
            start
        } else {
            32
        };
        let mut set = Set {
            channels,
            highres,
            start,
            end: [0; CHANNELS],
            joint: [None; CHANNELS],
            shuff: [0; CHANNELS],
            bhuff: [0; CHANNELS],
            sel: [[0; SELECTED]; CHANNELS],
        };
        for e in set.end.iter_mut().take(channels) {
            *e = r.read(6)? as usize + 1;
        }
        // `JOINX96` names the source as the core's `JOINX` does, from 1, in the first set; in
        // the second, ffmpeg's decoder reads it from 2 (`docs/observations/dts-extensions.md`),
        // and how a later set names it wasn't observed.
        let base = match index {
            0 => 1,
            1 => 2,
            _ => 0,
        };
        for (ch, j) in set.joint.iter_mut().enumerate().take(channels) {
            let code = r.read(3)? as usize;
            if code == 0 {
                continue;
            }
            if base == 0 {
                return Err(r.unsupported("DTS X96 joint intensity past the second channel set"));
            }
            *j = code.checked_sub(base);
            if j.is_none_or(|source| source >= ch) {
                return Err(
                    r.invalid("a DTS X96 joint intensity source that isn't a channel before")
                );
            }
        }
        for s in set.shuff.iter_mut().take(channels) {
            *s = r.read(3)? as u8;
            if *s > 5 {
                return Err(r.invalid("a DTS X96 scale factor code book selector past 5"));
            }
        }
        for b in set.bhuff.iter_mut().take(channels) {
            *b = r.read(3)? as u8;
        }
        // SEL96 for ABITS96 2 in 1 bit, 3 to 6 in 2, 7 in 3, and with HIGHRESFLAG96K 8 to 11
        // in 3 more.
        let last = if highres { SELECTED } else { 6 };
        for q in 0..last {
            let width = match q {
                0 => 1,
                1..=4 => 2,
                _ => 3,
            };
            for sel in set.sel.iter_mut().take(channels) {
                if let Some(s) = sel.get_mut(q) {
                    *s = r.read(width)? as u8;
                }
            }
        }
        Ok(set)
    }
}

#[cfg(test)]
mod tests;
