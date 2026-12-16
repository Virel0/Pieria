//! A WavPack track's frames from Matroska, with the correction blocks a hybrid stream's blocks
//! carry beside them.

use std::ops::ControlFlow;

use pieria_core::{Error, Limits};

use super::{Sent, wavpack_audio};
use crate::sink::Sink;

/// A WavPack track's decoder, the format version the track's setup gives, the speakers of the
/// channel mask last seen, and the correction blocks the next packet's block carries.
pub(crate) struct WavPackFrames {
    decoder: pieria_wavpack::Decoder,
    version: u16,
    layout: Option<(u32, Vec<u32>)>,
    /// The BlockAdditional with BlockAddID 1 of the next packet's block, empty where it has
    /// none ([`super::Frames::correction`]).
    pub(super) correction: Vec<u8>,
}

impl WavPackFrames {
    /// A decoder for the track whose codec private data is `private`.
    pub(super) fn new(private: &[u8], limits: &Limits) -> Self {
        let version = match private {
            [a, b, ..] => u16::from_le_bytes([*a, *b]),
            _ => 0x410,
        };
        Self {
            decoder: pieria_wavpack::Decoder::new(*limits),
            version,
            layout: None,
            correction: Vec::new(),
        }
    }

    /// Decodes the frame a packet holds, a hybrid one's blocks with their corrections where the
    /// packet's block carries them, and sends it on.
    pub(super) fn decode(&mut self, data: &[u8], sink: &mut Sink<'_, '_>) -> Result<Sent, Error> {
        let mut sent = Ok(ControlFlow::Continue(()));
        let mut corrections = pieria_wavpack::MatroskaCorrections::new(&self.correction);
        for block in pieria_wavpack::matroska_blocks(data, self.version) {
            let (header, body) = block?;
            let paired = corrections.paired(&header);
            if let Some(frame) = self.decoder.block_corrected(&header, body, paired)? {
                let (audio, order) = wavpack_audio(&frame, &mut self.layout);
                sent = sink.send(&audio, order);
            }
        }
        Ok(sent.map(|flow| (flow, data.len())))
    }
}
