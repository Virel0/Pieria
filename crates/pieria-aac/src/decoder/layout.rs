//! The layout a decoder reads frames by: a channel configuration's, or a program
//! configuration's from the setup or a frame, and what a change of layout keeps
//! (`docs/decisions/aac-program-config.md`).

use pieria_core::Error;

use super::{Decoder, FRAME, Fill, LAYOUTS, Slot};
use crate::ics::Channel;
use crate::program::{Element, Program};
use crate::stereo::MidSide;

impl Decoder {
    /// Lays frames out by the stream's channel configuration again (none for 0), dropping the
    /// program configuration a frame brought.
    pub(super) fn use_configuration(&mut self) {
        self.program = None;
        let elements = self
            .configuration
            .checked_sub(1)
            .and_then(|i| LAYOUTS.get(usize::from(i)))
            .map_or(&[][..], |l| *l);
        self.configure(elements.iter().map(|&e| (e, None)));
    }

    /// Lays frames out by `program` from now on, unless it's the one in force. A stream with
    /// SBR is refused from then on, as SBR wasn't observed with a program configuration.
    pub(super) fn set_program(&mut self, program: Program) -> Result<(), Error> {
        if self.program.as_ref() == Some(&program) {
            return Ok(());
        }
        if self.with_sbr.is_some() {
            return Err(self.refuse("SBR with a program configuration"));
        }
        self.configure(program.elements.iter().map(|&(e, tag)| (e, Some(tag))));
        self.program = Some(program);
        Ok(())
    }

    /// What a program configuration the decoder can't lay out (`error`) makes of the frame:
    /// before any layout, a refusal of the whole stream, as no frame could decode; with one, the
    /// frame alone is invalid, as damage can make one out of any frame.
    pub(super) fn refusal_of(&mut self, error: Error) -> Error {
        match error {
            Error::Unsupported { what, .. } if self.layout.is_empty() => self.refuse(what),
            Error::Unsupported { what, .. } => Error::Invalid { at: 0, what },
            other => other,
        }
    }

    /// Lays frames out by `elements`. As ffmpeg carries them, the n-th element of each kind
    /// takes the transform's overlap the n-th element of that kind left, in whichever layout
    /// last had one (kept meanwhile, unplayed), or starts from silence.
    pub(super) fn configure(&mut self, elements: impl Iterator<Item = (Element, Option<u8>)>) {
        let old = std::mem::take(&mut self.layout);
        let mut old_synth = std::mem::take(&mut self.synth).into_iter();
        for (i, slot) in old.iter().enumerate() {
            let nth = old.get(..i).unwrap_or_default().iter();
            let nth = nth.filter(|s| s.element == slot.element).count();
            for c in 0..slot.element.channels() {
                let synth = old_synth.next().unwrap_or_default();
                let key = (slot.element, nth, c);
                self.kept.retain(|(k, _)| *k != key);
                self.kept.push((key, synth));
            }
        }
        let (mut channel, mut pair) = (0, 0);
        for (element, tag) in elements {
            let nth = self.layout.iter().filter(|s| s.element == element).count();
            self.layout.push(Slot {
                element,
                tag,
                channel,
                pair,
            });
            for c in 0..element.channels() {
                let found = self.kept.iter().position(|(k, _)| *k == (element, nth, c));
                let synth = found.map(|i| self.kept.swap_remove(i).1);
                self.synth.push(synth.unwrap_or_default());
            }
            channel += element.channels();
            pair += usize::from(element == Element::Pair);
        }
        self.channels = vec![Channel::default(); channel];
        self.mid_side = vec![MidSide::default(); pair];
        self.out = vec![0.0; channel * FRAME];
        let coded = self.layout.iter().filter(|s| s.element != Element::Low);
        self.sbr = vec![Fill::default(); coded.count()];
    }
}
