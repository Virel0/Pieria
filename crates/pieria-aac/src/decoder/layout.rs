//! The layout a decoder reads frames by: a channel configuration's, or a program
//! configuration's from the setup or a frame, and what a change of layout keeps
//! (`docs/decisions/aac-program-config.md`).

use pieria_core::Error;

use super::coupling::Coupling;
use super::{Decoder, FRAME, Fill, Slot, layout_of};
use crate::bits::Bits;
use crate::ics::Channel;
use crate::program::{Element, Program};
use crate::stereo::MidSide;
use crate::synth::Synth;

/// The most channels a frame's layout has for ffmpeg to make a later program in the frame an
/// error; with more it reads the program past (`docs/observations/aac-program-config.md`).
const LATER_PROGRAM_ERROR: usize = 8;

/// What a decoder lays frames out by, kept while a frame that changed it is decoded.
#[derive(Debug)]
pub(super) struct Before {
    layout: Vec<Slot>,
    program: Option<Program>,
    channels: Vec<Channel>,
    mid_side: Vec<MidSide>,
    synth: Vec<Synth>,
    kept: Vec<((Element, usize, usize), Synth)>,
    out: Vec<f32>,
    sbr: Vec<Fill>,
    coupling: Vec<Coupling>,
}

impl Before {
    /// The layout the frame replaced.
    pub(super) fn layout(&self) -> &[Slot] {
        &self.layout
    }
}

impl Decoder {
    /// Lays frames out by the stream's channel configuration again (none for 0), dropping the
    /// program configuration a frame brought.
    pub(super) fn use_configuration(&mut self) {
        self.program = None;
        let elements = layout_of(self.configuration).unwrap_or_default();
        self.configure(elements.iter().map(|&e| (e, None)));
        self.coupling.clear();
    }

    /// Lays frames out by `program` from now on, unless it's the one in force.
    pub(super) fn set_program(&mut self, program: Program) {
        if self.program.as_ref() == Some(&program) {
            return;
        }
        self.configure(program.elements.iter().map(|&(e, tag)| (e, Some(tag))));
        // A coupling channel the frame's first layout had goes on with its own overlap, after
        // the configuration's layout between programs in frames too.
        let mut old = match &self.before {
            Some(before) => before.coupling.clone(),
            None => std::mem::take(&mut self.coupling),
        };
        self.coupling = (program.coupling.iter())
            .map(|&t| match old.iter().position(|c| c.tag == t) {
                Some(i) => old.swap_remove(i),
                None => Coupling::new(t),
            })
            .collect();
        self.program = Some(program);
    }

    /// Lays the frame being read out by its first program, `program`, keeping the layout it
    /// replaces until the frame decodes ([`Decoder::decode`] puts it back if it doesn't).
    pub(super) fn frame_program(&mut self, program: Program) {
        if self.program.as_ref() != Some(&program) {
            self.keep_layout();
        }
        self.set_program(program);
    }

    /// Keeps the layout in force, if the frame being decoded hasn't kept one already.
    pub(super) fn keep_layout(&mut self) {
        if self.before.is_none() {
            self.before = Some(Box::new(Before {
                layout: self.layout.clone(),
                program: self.program.clone(),
                channels: self.channels.clone(),
                mid_side: self.mid_side.clone(),
                synth: self.synth.clone(),
                kept: self.kept.clone(),
                out: self.out.clone(),
                sbr: self.sbr.clone(),
                coupling: self.coupling.clone(),
            }));
        }
    }

    /// Puts back the layout a frame that didn't decode replaced.
    pub(super) fn restore(&mut self, before: Before) {
        let Before {
            layout,
            program,
            channels,
            mid_side,
            synth,
            kept,
            out,
            sbr,
            coupling,
        } = before;
        (self.layout, self.program, self.channels) = (layout, program, channels);
        (self.mid_side, self.synth, self.kept) = (mid_side, synth, kept);
        (self.out, self.sbr, self.coupling) = (out, sbr, coupling);
    }

    /// Whether the frame being decoded changed a layout with coupling channels in a way ffmpeg's
    /// output didn't follow: other channel elements, or without one of its coupling channels.
    /// ffmpeg went on unchanged through a program that only names other speakers, and a
    /// layout without coupling channels gaining them starts them as a stream's start does
    /// (`docs/observations/aac-coupling.md`).
    pub(super) fn coupling_changed(&self) -> bool {
        self.before.as_ref().is_some_and(|b| {
            let elements = |l: &[Slot]| l.iter().map(|s| (s.element, s.tag)).collect::<Vec<_>>();
            let kept = b
                .coupling
                .iter()
                .all(|c| self.coupling.iter().any(|n| n.tag == c.tag));
            !b.coupling.is_empty() && (elements(&b.layout) != elements(&self.layout) || !kept)
        })
    }

    /// Whether frames have a layout: a channel configuration's, or a program's.
    pub(super) fn has_layout(&self) -> bool {
        self.configuration != 0 || self.program.is_some()
    }

    /// A later program in the frame, read past: ffmpeg reads it past when the frame's layout
    /// has more than 8 channels, and otherwise makes the frame an error, so it's invalid.
    pub(super) fn later_program(&self, bits: &Bits<'_>) -> Result<(), Error> {
        if self.channels.len() <= LATER_PROGRAM_ERROR {
            return Err(bits.invalid("a second program configuration in a frame"));
        }
        Ok(())
    }

    /// What a program configuration the decoder can't lay out (`error`) makes of the frame:
    /// before any layout, a refusal of the whole stream, as no frame could decode; with one, the
    /// frame alone is invalid, as damage can make one out of any frame.
    pub(super) fn refusal_of(&mut self, error: Error) -> Error {
        match error {
            Error::Unsupported { what, .. } if !self.has_layout() => self.refuse(what),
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

#[cfg(test)]
mod tests;
