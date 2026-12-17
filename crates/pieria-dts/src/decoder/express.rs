//! DTS Express in the core decoder: a DTS-HD frame without a core whose substream carries LBR
//! alone, decoded by [`LbrDecoder`] to its embedded stereo downmix (`docs/decisions/dts-lbr.md`).

use pieria_core::Error;
use pieria_headers::ac3::location;
use pieria_headers::dts::DtsCore;
use pieria_headers::dts_uhd::channel;

use super::{Decoder, Frame};
use crate::layout::Layout;
use crate::lbr::LbrDecoder;

/// The speakers of the stereo downmix's two channels.
const SPEAKERS: [u32; 2] = [channel::L, channel::R];
/// Stereo, `AMODE` 2.
const STEREO: u8 = 2;

impl Decoder {
    /// Decodes an LBR frame as a frame of two channels: its stereo downmix described as a stereo
    /// core of the frame's size, complete only where [`LbrDecoder`] marks it so.
    pub(super) fn express(&mut self, data: &[u8]) -> Result<(Frame<'_>, usize), Error> {
        let lbr: &mut LbrDecoder = &mut self.lbr;
        let (frame, used) = lbr.decode(data)?;
        let audio = frame.audio;
        let core = DtsCore {
            normal: true,
            samples: audio.len as u32,
            size: used,
            amode: STEREO,
            channels: Some(u32::from(audio.channels)),
            lfe: false,
            sample_rate: audio.sample_rate,
            bit_rate: None,
            extension: None,
            source_bits: None,
            es: false,
        };
        let frame = Frame {
            audio,
            layout: Layout {
                amode: STEREO,
                lfe: false,
            },
            locations: location::L | location::R,
            core,
            dialnorm: 0,
            substream: true,
            speakers: &SPEAKERS,
            complete: frame.complete,
            damaged: false,
        };
        Ok((frame, used))
    }
}
