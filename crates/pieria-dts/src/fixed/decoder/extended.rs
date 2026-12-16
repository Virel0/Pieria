//! The core's extensions in fixed point, for lossless channels coded over an extended core:
//! XCH's and XXCH's channel sets decoded as the core's own channels are, through filter banks of
//! their own, and XBR's residuals added with table 6-16's integer arithmetic. The downmixes the
//! encoder embedded in the core's channels are left in them, as ffmpeg's decoder joins lossless
//! channels to them (`docs/observations/dts-extensions.md`). X96's residual is left out: ffmpeg's
//! decoder doesn't add it under lossless audio, at either rate.

use pieria_core::Error;
use pieria_headers::dts::DtsFrame;

use super::{FixedDecoder, refuse, unsupported};
use crate::bits::Bits;
use crate::decoder::extended::{Parts, locate};
use crate::extension::ChannelSet;
use crate::fixed::{Synthesis, wide};
use crate::header::{BANDS, CHANNELS, Header};
use crate::subframe::{self, History, PER_SUBSUBFRAME, SLOTS, Subbands, Transients};
use crate::xbr::{self, Target};

/// `EXT_AUDIO_ID` of X96 in a core frame (table 5-11).
const X96: u8 = 2;

/// One extension channel set's state from frame to frame.
#[derive(Debug, Clone)]
pub(super) struct Extra {
    pub(super) subbands: Box<Subbands<i32>>,
    history: Box<History<i32>>,
    pub(super) synthesis: [Synthesis; CHANNELS],
    pub(super) wide: [wide::Synthesis; CHANNELS],
    /// Each subframe's transient modes, which XBR takes.
    transients: Box<[Transients; 16]>,
}

impl Default for Extra {
    fn default() -> Self {
        Self {
            subbands: Box::new([[[0; BANDS]; SLOTS]; CHANNELS]),
            history: Box::new([[[0; 4]; BANDS]; CHANNELS]),
            synthesis: Default::default(),
            wide: Default::default(),
            transients: Box::new([[[0; BANDS]; CHANNELS]; 16]),
        }
    }
}

impl FixedDecoder {
    /// Decodes the extensions of the frame `whole` describes, whose core `h` heads and whose
    /// audio ended at bit `end`, its subframes' first slots and slots `slots`: XCH's and XXCH's
    /// channel sets, then XBR's residuals added to the core's and their subband samples. Gives
    /// whether an extension set's prediction took samples from the frame before.
    pub(super) fn extensions(
        &mut self,
        data: &[u8],
        whole: &DtsFrame,
        h: &Header,
        end: usize,
        slots: &[(usize, usize)],
    ) -> Result<bool, Error> {
        self.sets.clear();
        self.core_speakers = None;
        let Some(core) = whole.core.as_ref() else {
            return Ok(false);
        };
        let parts = Parts::of(data, whole, core, end);
        // X96 says the core is a 96 kHz stream's; ffmpeg's decoder takes the rate from the
        // lossless audio over it and leaves X96's residual out, so until lossless audio has said
        // the rate it isn't known. After that, a frame whose lossless audio is missing or
        // damaged keeps the rate, so that it alone is lost, as without X96.
        let x96 =
            h.core.extension == Some(X96) || parts.asset.as_ref().is_some_and(|a| a.x96.is_some());
        if x96 && !self.rated {
            return Err(unsupported(
                "DTS X96 in fixed point before lossless audio gives the rate",
            ));
        }
        let located = locate(&parts, h)?;
        if located.skipped {
            return Err(unsupported(
                "DTS core extensions the fixed-point decoder doesn't decode",
            ));
        }
        let mut reads_history = false;
        for (index, (set, mut r)) in located.sets.into_iter().enumerate() {
            refuse(&set.header)?;
            reads_history |= self.decode_set(index, &set, &mut r, slots)?;
            self.sets.push(set);
        }
        self.core_speakers = located.core_speakers;
        if let Some(asset) = &parts.asset
            && let Some((offset, size)) = asset.xbr
        {
            let data = asset
                .data
                .get(offset..offset + size)
                .ok_or(Error::Invalid {
                    at: 0,
                    what: "DTS-HD XBR data past their asset",
                })?;
            self.add_xbr(data, h, slots)?;
        }
        Ok(reads_history)
    }

    /// Decodes channel set `index`'s subframes from `r`, one for each of the core's at `slots`;
    /// gives whether prediction took samples from the frame before.
    fn decode_set(
        &mut self,
        index: usize,
        set: &ChannelSet,
        r: &mut Bits<'_>,
        slots: &[(usize, usize)],
    ) -> Result<bool, Error> {
        if self.extra.len() <= index {
            self.extra.resize_with(index + 1, Extra::default);
        }
        let Some(extra) = self.extra.get_mut(index) else {
            return Ok(false);
        };
        if !set.header.history {
            *extra.history = [[[0; 4]; BANDS]; CHANNELS];
        }
        for slot in extra.subbands.iter_mut().flatten() {
            slot.fill(0);
        }
        let (mut lfe, mut reads) = (Vec::new(), false);
        for (&(at, n), tmode) in slots.iter().zip(extra.transients.iter_mut()) {
            let d = subframe::decode(
                r,
                &set.header,
                at,
                &mut extra.subbands,
                &extra.history,
                &mut lfe,
                Some(n / PER_SUBSUBFRAME),
            )?;
            *tmode = d.tmode;
            reads |= d.history;
        }
        subframe::keep(&extra.subbands, set.header.blocks, &mut extra.history);
        Ok(reads)
    }

    /// Adds the residuals of the XBR frame `data` to the core's subband samples and the
    /// extension sets': its first channel set to the core's channels, each after it to the
    /// channels of the set in its place, each with that set's own `SHUFF` and transient modes.
    /// Damaged XBR data are an error.
    fn add_xbr(&mut self, data: &[u8], h: &Header, slots: &[(usize, usize)]) -> Result<(), Error> {
        let mut targets = vec![Target {
            subbands: &mut self.subbands,
            channels: h.channels,
            shuff: &h.shuff,
            transients: &self.transients,
        }];
        for (set, extra) in self.sets.iter().zip(self.extra.iter_mut()) {
            targets.push(Target {
                subbands: &mut extra.subbands,
                channels: set.header.channels,
                shuff: &set.header.shuff,
                transients: &extra.transients,
            });
        }
        let residual = self
            .residual
            .get_or_insert_with(|| Box::new([[[0; BANDS]; SLOTS]; CHANNELS]));
        match xbr::apply(data, &mut targets, slots, h.sync_each, residual)? {
            Some(false) => Ok(()),
            Some(true) => Err(Error::Invalid {
                at: 0,
                what: "damaged DTS-HD XBR data",
            }),
            None => Err(unsupported(
                "DTS-HD XBR for channels the core and its extensions don't have",
            )),
        }
    }
}
