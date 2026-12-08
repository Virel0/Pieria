//! Coupling channel elements: a channel decoded only to be added to other channels, each at
//! gains of its own, as ffmpeg decodes them (`docs/observations/aac-coupling.md`,
//! `docs/decisions/aac-coupling.md`). A dependent element adds its spectrum, before the
//! targets' TNS or after it; an independently switched one adds its own transform's output.

use pieria_core::Error;

use super::{Decoder, FRAME, Slot};
use crate::bits::Bits;
use crate::huffman::{books, scale_factor};
use crate::ics::{Channel, MAX_BANDS, Rate};
use crate::program::Element;
use crate::synth::Synth;
use crate::tables::SHORT_GAIN;

/// Each band's gain, by group.
type Gains = [[f32; MAX_BANDS]; 8];

/// The largest gain decoded: with spectra within [`MAX_LINE`], an independently switched
/// element's output times it stays far within `f32`'s range, for any number of elements.
const MAX_GAIN: f32 = (1u64 << 48) as f32;

/// The largest magnitude a line of a frame's spectra may reach, coupling and TNS done, for its
/// transform to stay finite; past it a frame is invalid (`docs/decisions/aac-coupling.md`).
pub(super) const MAX_LINE: f32 = (1u128 << 64) as f32;

/// One channel element an element adds to: its kind and tag, and the gain list of each of its
/// channels (a pair's left and right), None for a channel it leaves alone.
#[derive(Debug, Clone, Copy)]
struct Target {
    element: Element,
    tag: u8,
    lists: [Option<usize>; 2],
}

/// A coupling channel element of the program in force, and what the last frame's said.
#[derive(Debug, Clone)]
pub(super) struct Coupling {
    pub(super) tag: u8,
    /// Independent switching: its own transform's output is added, rather than its spectrum.
    independent: bool,
    /// For a dependent element: added after the targets' TNS rather than before.
    after_tns: bool,
    targets: Vec<Target>,
    channel: Channel,
    /// Each gain list: the first is 1 throughout.
    gains: Vec<Gains>,
    synth: Synth,
    out: Vec<f32>,
}

impl Coupling {
    /// The element with tag `tag`, before any frame.
    pub(super) fn new(tag: u8) -> Self {
        Self {
            tag,
            independent: false,
            after_tns: false,
            targets: Vec::new(),
            channel: Channel::default(),
            gains: Vec::new(),
            synth: Synth::default(),
            out: vec![0.0; FRAME],
        }
    }

    /// Reads the element after its tag: its switching, its targets, where it's added and how
    /// its gains read, its channel, then each gain list after the first.
    pub(super) fn read(&mut self, bits: &mut Bits<'_>, rate: &Rate) -> Result<(), Error> {
        self.independent = bits.bit()?;
        let count = bits.read(3)? + 1;
        self.targets.clear();
        let mut lists = 0;
        for _ in 0..count {
            let pair = bits.bit()?;
            let tag = bits.read(4)? as u8;
            let (element, l) = if pair {
                (Element::Pair, (bits.bit()?, bits.bit()?))
            } else {
                (Element::Single, (true, false))
            };
            // A pair's two flags: each channel its own list when both are set, both channels
            // one list when neither is.
            let target_lists = match l {
                (true, true) => [Some(lists), Some(lists + 1)],
                (true, false) => [Some(lists), None],
                (false, true) => [None, Some(lists)],
                (false, false) => [Some(lists), Some(lists)],
            };
            lists += if l == (true, true) { 2 } else { 1 };
            self.targets.push(Target {
                element,
                tag,
                lists: target_lists,
            });
        }
        self.after_tns = bits.bit()?;
        let sign = bits.bit()?;
        let scale = bits.read(2)?;
        self.channel.read(bits, rate, None)?;
        self.read_gains(bits, lists, sign, scale)
    }

    /// Reads the gain lists after the first: one value for the whole channel (always, with
    /// independent switching; otherwise when a flag says so), or one for each band that has
    /// a code book, by group, each the sum of the ones before.
    fn read_gains(
        &mut self,
        bits: &mut Bits<'_>,
        lists: usize,
        sign: bool,
        scale: u32,
    ) -> Result<(), Error> {
        let huffman = &books().scale_factors;
        let info = self.channel.info;
        self.gains.resize(lists, [[0.0; MAX_BANDS]; 8]);
        let (first, rest) = self
            .gains
            .split_first_mut()
            .ok_or(bits.invalid("a target"))?;
        for row in first.iter_mut() {
            row.fill(1.0);
        }
        for gains in rest {
            if self.independent || bits.bit()? {
                let g = gain(scale_factor(huffman.read(bits)?), scale, false, bits)?;
                for row in gains.iter_mut() {
                    row.fill(g);
                }
                continue;
            }
            let mut value = 0;
            let groups = gains.iter_mut().zip(&self.channel.books);
            for (row, books) in groups.take(info.group_count) {
                for (g, &book) in row.iter_mut().zip(books).take(info.max_sfb) {
                    *g = 0.0;
                    if book != 0 {
                        value += scale_factor(huffman.read(bits)?);
                        *g = gain(value, scale, sign, bits)?;
                    }
                }
            }
        }
        Ok(())
    }

    /// Each channel of `layout` the element adds to, with its gain list. A target the layout
    /// doesn't have is stepped over, as ffmpeg steps over it.
    fn channels<'a>(&'a self, layout: &'a [Slot]) -> impl Iterator<Item = (usize, usize)> + 'a {
        self.targets.iter().flat_map(move |t| {
            let slot = layout
                .iter()
                .find(|s| s.element == t.element && s.tag == Some(t.tag));
            (0..2).filter_map(move |side| {
                let list = (*t.lists.get(side)?)?;
                Some((slot?.channel + side, list))
            })
        })
    }

    /// Adds the spectrum, at gain list `list`, to `target`'s, line for line whatever their
    /// windows, in the target's scale: a short window's lines are eight times a long one's in
    /// this decoder, where ffmpeg's transform scales them.
    fn add_spectrum(&self, list: usize, target: &mut Channel, rate: &Rate) {
        let info = self.channel.info;
        let edges = info.bands(rate);
        let stride = if info.short() { 128 } else { 0 };
        let scale = match (info.short(), target.info.short()) {
            (true, false) => 1.0 / SHORT_GAIN,
            (false, true) => SHORT_GAIN,
            _ => 1.0,
        };
        let Some(gains) = self.gains.get(list) else {
            return;
        };
        let mut window = 0;
        for (&size, row) in info.groups.iter().zip(gains).take(info.group_count) {
            let size = usize::from(size);
            for (band, &g) in row.iter().enumerate().take(info.max_sfb) {
                let (Some(&lo), Some(&hi)) = (edges.get(band), edges.get(band + 1)) else {
                    continue;
                };
                let g = g * scale;
                for w in window..window + size {
                    let range = w * stride + usize::from(lo)..w * stride + usize::from(hi);
                    let (Some(to), Some(from)) = (
                        target.spectrum.get_mut(range.clone()),
                        self.channel.spectrum.get(range),
                    ) else {
                        continue;
                    };
                    for (t, &c) in to.iter_mut().zip(from) {
                        *t += c * g;
                    }
                }
            }
            window += size;
        }
    }
}

/// The gain of value `value` with scale `scale` (0 to 3): 2^(-value 2^scale / 8). With `sign`
/// the value's lowest bit is the gain's sign and the rest, shifted down, its value. A gain
/// past [`MAX_GAIN`] is invalid: ffmpeg's output there is no audio, and goes on to infinities
/// and NaNs.
fn gain(value: i32, scale: u32, sign: bool, bits: &Bits<'_>) -> Result<f32, Error> {
    let (value, negative) = if sign {
        (value >> 1, value & 1 == 1)
    } else {
        (value, false)
    };
    let g = 2f64.powf(-f64::from(value) * f64::from(1u32 << scale) / 8.0) as f32;
    if g > MAX_GAIN {
        return Err(bits.invalid("a coupling gain past 2^48"));
    }
    Ok(if negative { -g } else { g })
}

impl Decoder {
    /// Reads a coupling channel element after its type: one the program in force lists, once
    /// in the frame (`read`, a bit for each of the program's).
    pub(super) fn read_coupling(
        &mut self,
        bits: &mut Bits<'_>,
        read: &mut u32,
    ) -> Result<(), Error> {
        let tag = bits.read(4)? as u8;
        let index = self
            .coupling
            .iter()
            .position(|c| c.tag == tag)
            .ok_or(bits.invalid("a coupling channel the program doesn't list"))?;
        if *read >> index & 1 == 1 {
            return Err(bits.invalid("an element twice in a frame"));
        }
        *read |= 1 << index;
        let rate = self.rate;
        let coupling = self.coupling.get_mut(index);
        coupling
            .ok_or(bits.invalid("a coupling channel"))?
            .read(bits, &rate)
    }

    /// Whether every line of the frame's spectra, the channels' and the coupling channels', is
    /// within [`MAX_LINE`]: the products of gains and lines, and TNS, can leave `f32`'s range,
    /// as they can in ffmpeg, whose output then holds infinities and NaNs.
    pub(super) fn spectra_bounded(&self) -> bool {
        // Without an early exit, so that it runs over the lines in vector steps.
        let bounded =
            |c: &Channel| (c.spectrum.iter()).fold(true, |ok, x| ok & (x.abs() <= MAX_LINE));
        self.channels.iter().all(bounded) && self.coupling.iter().all(|c| bounded(&c.channel))
    }

    /// Turns the coupling channels' quantized values into their spectra, through their own TNS.
    pub(super) fn coupling_spectra(&mut self) {
        let rate = self.rate;
        for c in &mut self.coupling {
            let ch = &mut c.channel;
            ch.dequantize(&rate, &mut self.noise);
            ch.tns.apply(&mut ch.spectrum, &ch.info, &rate);
        }
    }

    /// Adds the dependent coupling channels added before the targets' TNS (`after_tns` false)
    /// or after it to their targets' spectra.
    pub(super) fn couple_spectra(&mut self, after_tns: bool) {
        let rate = self.rate;
        for c in &self.coupling {
            if c.independent || c.after_tns != after_tns {
                continue;
            }
            for (channel, list) in c.channels(&self.layout) {
                if let Some(target) = self.channels.get_mut(channel) {
                    c.add_spectrum(list, target, &rate);
                }
            }
        }
    }

    /// Runs the independently switched coupling channels' transforms and adds their output to
    /// their targets', each at its list's one gain.
    pub(super) fn couple_outputs(&mut self) {
        for c in &mut self.coupling {
            if !c.independent {
                continue;
            }
            let info = c.channel.info;
            c.synth
                .run(&c.channel.spectrum, info.sequence, info.shape, &mut c.out);
            for (channel, list) in c.channels(&self.layout) {
                let g = c.gains.get(list).and_then(|g| g.first()?.first());
                let g = g.copied().unwrap_or(0.0);
                let out = self.out.get_mut(channel * FRAME..(channel + 1) * FRAME);
                for (o, &x) in out.unwrap_or_default().iter_mut().zip(&c.out) {
                    *o += x * g;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
