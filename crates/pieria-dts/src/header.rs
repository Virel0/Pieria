//! A core frame's header (ETSI TS 102 114, 5.4): the bit stream header of table 5-1 and the
//! primary audio coding header of table 5-21.

use pieria_core::Error;
use pieria_headers::dts::{DtsCore, parse_core};

use crate::bits::Bits;

/// The most primary channels: five, the LFE channel apart (5.4.3).
pub(crate) const CHANNELS: usize = 5;
/// Subbands.
pub(crate) const BANDS: usize = 32;
/// Quantizers whose code book `SEL` chooses: `ABITS` 1 to 10.
pub(crate) const SELECTED: usize = 10;

/// The primary channels of each `AMODE` up to 9; higher modes have more than five.
const AMODE_CHANNELS: [usize; 10] = [1, 2, 2, 2, 2, 3, 3, 4, 4, 5];
/// The scale factor adjustments `ADJ` indexes (table 5-27).
const ADJUSTMENT: [f32; 4] = [1.0, 1.125, 1.25, 1.4375];

/// What a core frame's header says.
#[derive(Debug, Clone)]
pub(crate) struct Header {
    /// The fields `pieria_headers` reads.
    pub(crate) core: DtsCore,
    /// Subband samples per subband in the frame, `NBLKS` + 1.
    pub(crate) blocks: usize,
    /// Whether each subframe carries a dynamic range coefficient (`DYNF`).
    pub(crate) dynamic_range: bool,
    /// Whether CRC words follow the headers and side information (`CPF`).
    pub(crate) crc_present: bool,
    /// Whether `DSYNC` ends every subsubframe, not only every subframe (`ASPF`).
    pub(crate) sync_each: bool,
    /// The LFE flag, `LFF`: 0 none, 1 interpolated 128 times, 2 64 times.
    pub(crate) lff: u8,
    /// Whether ADPCM prediction carries on from the frame before (`HFLAG`).
    pub(crate) history: bool,
    /// Whether the perfect reconstruction filter is used (`FILTS`).
    pub(crate) perfect: bool,
    /// Whether the front and the surround pairs are coded as sum and difference (`SUMF`,
    /// `SUMS`); `AMODE` 3 codes the front pair so whatever `SUMF` says.
    pub(crate) sum_front: bool,
    pub(crate) sum_surround: bool,
    /// The dialogue normalisation gain in dB below full scale, 0 to 31 (table 5-20).
    pub(crate) dialnorm: u8,
    /// Subframes, `SUBFS` + 1.
    pub(crate) subframes: usize,
    /// Primary channels, `PCHS` + 1.
    pub(crate) channels: usize,
    /// Each channel's active subbands, `SUBS` + 2.
    pub(crate) subbands: [usize; CHANNELS],
    /// Each channel's first subband coded by vector quantization, `VQSUB` + 1.
    pub(crate) vq_start: [usize; CHANNELS],
    /// Each channel's joint intensity source, `JOINX` − 1, if it has one.
    pub(crate) joint: [Option<usize>; CHANNELS],
    /// Each channel's code book selectors: `THUFF`, `SHUFF` and `BHUFF`.
    pub(crate) thuff: [u8; CHANNELS],
    pub(crate) shuff: [u8; CHANNELS],
    pub(crate) bhuff: [u8; CHANNELS],
    /// Each channel's code book selector `SEL` for `ABITS` 1 to 10.
    pub(crate) sel: [[u8; SELECTED]; CHANNELS],
    /// Each channel's scale factor adjustment for `ABITS` 1 to 10, 1 where `SEL` chooses no
    /// Huffman code.
    pub(crate) adjust: [[f32; SELECTED]; CHANNELS],
}

impl Header {
    /// Reads the headers `r` starts at, leaving it at the first subframe.
    pub(crate) fn read(data: &[u8], r: &mut Bits<'_>) -> Result<Self, Error> {
        let core = parse_core(data)?;
        r.skip(32 + 1 + 5)?; // SYNC, FTYPE, SHORT
        let crc_present = r.flag()?;
        let blocks = r.read(7)? as usize + 1;
        r.skip(14 + 6 + 4 + 5 + 1)?; // FSIZE, AMODE, SFREQ, RATE, FixedBit
        let dynamic_range = r.flag()?;
        r.skip(1 + 1 + 1 + 3 + 1)?; // TIMEF, AUXF, HDCD, EXT_AUDIO_ID, EXT_AUDIO
        let sync_each = r.flag()?;
        let lff = r.read(2)? as u8;
        let history = r.flag()?;
        if crc_present {
            r.skip(16)?; // HCRC, which 5.4.2 says not to test
        }
        let perfect = r.flag()?;
        let vernum = r.read(4)?;
        r.skip(2 + 3)?; // CHIST, PCMR
        let (sum_front, sum_surround) = (r.flag()?, r.flag()?);
        let dialnorm = r.read(4)? as u8 + if vernum == 6 { 16 } else { 0 };
        if vernum > 7 {
            // Table 5-16: a decoder not made for these revisions mutes them.
            return Err(r.unsupported("a DTS encoder revision past 7"));
        }
        let Some(&modes) = AMODE_CHANNELS.get(usize::from(core.amode)) else {
            return Err(r.unsupported("a DTS channel arrangement of more than five channels"));
        };
        let mut h = Self {
            core,
            blocks,
            dynamic_range,
            crc_present,
            sync_each,
            lff,
            history,
            perfect,
            sum_front: sum_front || core.amode == 3,
            sum_surround,
            dialnorm: if matches!(vernum, 6 | 7) { dialnorm } else { 0 },
            subframes: r.read(4)? as usize + 1,
            channels: r.read(3)? as usize + 1,
            subbands: [0; CHANNELS],
            vq_start: [0; CHANNELS],
            joint: [None; CHANNELS],
            thuff: [0; CHANNELS],
            shuff: [0; CHANNELS],
            bhuff: [0; CHANNELS],
            sel: [[0; SELECTED]; CHANNELS],
            adjust: [[1.0; SELECTED]; CHANNELS],
        };
        if h.channels != modes {
            return Err(r.invalid("a DTS channel count its channel arrangement doesn't have"));
        }
        h.coding(r)?;
        if h.crc_present {
            r.skip(16)?; // AHCRC, which 5.4.3 says not to test
        }
        Ok(h)
    }

    /// The header of `channels` channels an extension (XCH, XXCH) codes as the core codes its
    /// own, in the core frame `self` heads: its fields after `PCHS` are still to be read
    /// ([`Self::coding`]); the rest are the core's, but for the LFE channel, dynamic range and
    /// sum and difference coding, which an extension's channels don't have.
    pub(crate) fn extension(&self, channels: usize) -> Self {
        Self {
            channels,
            lff: 0,
            dynamic_range: false,
            sum_front: false,
            sum_surround: false,
            subbands: [0; CHANNELS],
            vq_start: [0; CHANNELS],
            joint: [None; CHANNELS],
            thuff: [0; CHANNELS],
            shuff: [0; CHANNELS],
            bhuff: [0; CHANNELS],
            sel: [[0; SELECTED]; CHANNELS],
            adjust: [[1.0; SELECTED]; CHANNELS],
            ..self.clone()
        }
    }

    /// Reads the fields of the primary audio coding header after `PCHS` (table 5-21), which the
    /// XCH and XXCH headers repeat for their channels (tables 6-18 and 6-23), up to `ADJ`.
    pub(crate) fn coding(&mut self, r: &mut Bits<'_>) -> Result<(), Error> {
        let n = self.channels;
        for s in self.subbands.iter_mut().take(n) {
            *s = r.read(5)? as usize + 2;
            if *s > BANDS {
                return Err(r.invalid("more DTS subbands than there are"));
            }
        }
        for v in self.vq_start.iter_mut().take(n) {
            *v = r.read(5)? as usize + 1;
        }
        for (ch, j) in self.joint.iter_mut().enumerate().take(n) {
            let code = r.read(3)? as usize;
            *j = code.checked_sub(1);
            if j.is_some_and(|source| source >= n || source == ch) {
                return Err(r.invalid("a DTS joint intensity source that isn't another channel"));
            }
        }
        for t in self.thuff.iter_mut().take(n) {
            *t = r.read(2)? as u8;
        }
        for s in self.shuff.iter_mut().take(n) {
            *s = r.read(3)? as u8;
        }
        for b in self.bhuff.iter_mut().take(n) {
            *b = r.read(3)? as u8;
        }
        let books = self.shuff.iter().take(n).chain(self.bhuff.iter().take(n));
        if books.into_iter().any(|&c| c == 7) {
            return Err(r.invalid("a DTS code book selector the specification calls invalid"));
        }
        // SEL for ABITS 1 in 1 bit, 2 to 5 in 2, 6 to 10 in 3; each Huffman code book chosen
        // brings an ADJ index.
        let width = |q: usize| match q {
            0 => 1,
            1..=4 => 2,
            _ => 3,
        };
        for q in 0..SELECTED {
            for sel in self.sel.iter_mut().take(n) {
                if let Some(s) = sel.get_mut(q) {
                    *s = r.read(width(q))? as u8;
                }
            }
        }
        for q in 0..SELECTED {
            let huffman = (1u8 << width(q)) - 1;
            for (sel, adjust) in self.sel.iter().zip(&mut self.adjust).take(n) {
                if sel.get(q).is_some_and(|&s| s < huffman)
                    && let Some(a) = adjust.get_mut(q)
                {
                    *a = ADJUSTMENT.get(r.read(2)? as usize).copied().unwrap_or(1.0);
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
