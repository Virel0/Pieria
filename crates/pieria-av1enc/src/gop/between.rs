//! Pictures coded in another order than they are shown: groups of 2, 4 or 8 whose last
//! picture is coded first, from the last of the group before, and the rest between two
//! coded already, from both. A picture nothing predicts from is coded for little.

use pieria_core::Error;

use super::ahead::Small;
use super::{Gop, Lean};
use crate::cdf::Cdfs;
use crate::encoder::flow::lean::Places;
use crate::encoder::{Encoded, Picture};
use crate::lean::knob;
use crate::obu::{self, kind};
use crate::order::{self, Order};
use crate::rate::scaled;

/// The place of a frame nothing predicts from, among the frames kept.
const SCRATCH: usize = 4;

/// What a sequence keeps of its groups.
#[derive(Debug, Clone, Default)]
pub(super) struct Between {
    /// Pictures a group; under 2, each is coded as it comes.
    pub(super) size: usize,
    /// The pictures waiting for their group.
    held: Vec<[Vec<u16>; 3]>,
    /// The means of each, and of the last picture coded.
    small: Vec<Small>,
    before: Small,
    /// The place of the frame the next group starts from, and its number since the key
    /// frame.
    left: usize,
    shown: u32,
    /// The CDFs the frame at each place saved.
    cdfs: [Option<Box<Cdfs>>; 4],
}

/// One step of a group's coding.
#[derive(Debug, Clone, Copy)]
enum Step {
    /// Code `picture` of the group from `last`, and from `back` too if there is one, each a
    /// picture of the group or, for none, the last of the group before. `depth` is none for
    /// the group's last picture, and `leaf` set for a picture nothing predicts from.
    Code {
        picture: usize,
        last: Option<usize>,
        back: Option<usize>,
        depth: Option<usize>,
        leaf: bool,
    },
    /// Show `picture`, coded before.
    Show { picture: usize },
}

/// The steps for the pictures after `lo` and before `hi`, both coded.
fn middles(lo: Option<usize>, hi: usize, depth: usize, out: &mut Vec<Step>) {
    let first = lo.map_or(0, |lo| lo + 1);
    if hi <= first {
        return;
    }
    let picture = (first + hi) / 2;
    let leaf = hi - first == 1;
    out.push(Step::Code {
        picture,
        last: lo,
        back: Some(hi),
        depth: Some(depth),
        leaf,
    });
    middles(lo, picture, depth + 1, out);
    if !leaf {
        out.push(Step::Show { picture });
    }
    middles(Some(picture), hi, depth + 1, out);
}

/// The steps of a group of `count` pictures.
fn steps(count: usize) -> Vec<Step> {
    let last = count - 1;
    let mut out = vec![Step::Code {
        picture: last,
        last: None,
        back: None,
        depth: None,
        leaf: false,
    }];
    middles(None, last, 0, &mut out);
    if count > 1 {
        out.push(Step::Show { picture: last });
    }
    out
}

impl Gop {
    /// The sequence coding its pictures in groups of `pictures` (2, 4 or 8; other counts
    /// take the next one down, and under 2 each picture is coded as it comes): only with
    /// [`crate::Preset::LIVE`] and without loop restoration. Such a sequence takes its
    /// pictures through [`Gop::push`] and [`Gop::flush`].
    pub fn with_between(mut self, pictures: u32) -> Self {
        self.between.size = match pictures {
            0..2 => 1,
            2..4 => 2,
            4..8 => 4,
            _ => 8,
        };
        self.settle()
    }

    /// Whether the stream has order hints follows from the preset and tools too.
    pub(super) fn settle(mut self) -> Self {
        self.encoder.ordered = self.between.size > 1 && self.encoder.lean();
        self
    }

    /// Takes the next picture and gives the temporal units that are ready, in order, each
    /// showing one picture: none while a group fills, several once it is coded.
    pub fn push(&mut self, picture: &Picture<'_>) -> Result<Vec<Encoded>, Error> {
        if !self.encoder.ordered {
            return Ok(vec![self.encode(picture)?]);
        }
        let held = self.between.held.len() as u32;
        if !self.fresh || self.since_key.saturating_add(held) >= self.key_interval {
            let mut out = self.flush()?;
            self.encoder.order = Some(Order {
                hint: 0,
                show: true,
                refresh: u8::MAX,
                slots: [0; 7],
                primary: None,
                two: false,
                skip_mode: false,
            });
            let coded = self.encode(picture);
            self.encoder.order = None;
            out.push(coded?);
            self.between.before = self.small_of(picture);
            self.between.left = 0;
            self.between.shown = 0;
            self.between.cdfs = Default::default();
            if let [first, ..] = &mut self.between.cdfs {
                *first = self.cdfs.take();
            }
            return Ok(out);
        }
        let copy = [picture.y.to_vec(), picture.u.to_vec(), picture.v.to_vec()];
        self.between.held.push(copy);
        let small = self.small_of(picture);
        self.between.small.push(small);
        if self.between.held.len() < self.between.size {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        while !self.between.held.is_empty() {
            let count = self.bearable();
            out.extend(self.group(count)?);
        }
        Ok(out)
    }

    /// Codes the pictures still waiting, in smaller groups, and gives their temporal units.
    pub fn flush(&mut self) -> Result<Vec<Encoded>, Error> {
        let mut out = Vec::new();
        while !self.between.held.is_empty() {
            let left = self.between.held.len();
            let count = self.bearable().min(1usize << left.ilog2());
            out.extend(self.group(count)?);
        }
        Ok(out)
    }

    /// The means of `picture`.
    fn small_of(&self, picture: &Picture<'_>) -> Small {
        let s = self.encoder.settings();
        Small::of(picture.y, s.width as usize, s.bit_depth)
    }

    /// How many of the pictures waiting make the next group: as many as are predicted from
    /// the picture before the group not much worse than each from the one before it.
    fn bearable(&self) -> usize {
        let b = &self.between;
        let most = 1usize << b.small.len().min(b.size).max(1).ilog2();
        let mut near = 0u64;
        let mut before = &b.before;
        let mut count = 1;
        for (n, small) in b.small.iter().enumerate().take(most) {
            near += small.apart(before);
            before = small;
            let pictures = n + 1;
            if pictures > 1 && pictures.is_power_of_two() {
                let far = small.apart(&b.before);
                let each = (near / pictures as u64).max(1);
                if knob("DBG", 0) == 2 {
                    eprintln!("ahead {pictures}: far {far} each {each} ratio {:.2}", far as f64 / each as f64);
                }
                if far * 100 <= each * knob("AD", 100_000) as u64 {
                    count = pictures;
                }
            }
        }
        count
    }

    /// Codes the first `count` pictures waiting as one group.
    fn group(&mut self, count: usize) -> Result<Vec<Encoded>, Error> {
        let pictures: Vec<_> = self.between.held.drain(..count).collect();
        let mut small: Vec<_> = self.between.small.drain(..count).collect();
        if let Some(last) = small.pop() {
            self.between.before = last;
        }
        let encoder = &self.encoder;
        let depth = encoder.settings().bit_depth;
        let mut state = self.rate.clone();
        let base = match state.as_mut() {
            Some(state) => {
                state.steep(encoder.fast());
                state.quantizer(false, self.key_interval)
            }
            None => encoder.settings().quantizer,
        };
        let (left, right) = (self.between.left, self.between.left ^ 1);
        let mut places = vec![SCRATCH; count];
        let mut hidden: Vec<Option<([Vec<u16>; 3], u8)>> = vec![None; count];
        let mut pending = Vec::new();
        let mut out = Vec::with_capacity(count);
        let mut bits = 0.0;
        let unit = |pending: &mut Vec<u8>, with_header: bool| {
            let mut data = Vec::with_capacity(pending.len() + 64);
            obu::obu(kind::TEMPORAL_DELIMITER, &[], &mut data);
            if with_header {
                obu::obu(kind::SEQUENCE_HEADER, &encoder.header(), &mut data);
            }
            data.append(pending);
            data
        };
        for step in steps(count) {
            let (picture, last, back, level, leaf) = match step {
                Step::Show { picture } => {
                    let with_header = !pending.is_empty();
                    let mut data = unit(&mut pending, with_header);
                    let place = places.get(picture).copied().unwrap_or(0);
                    order::show_existing(place as u8, &mut data);
                    let kept = hidden.get_mut(picture).and_then(Option::take);
                    let (reconstruction, quantizer) = kept.unwrap_or_default();
                    out.push(Encoded {
                        data,
                        reconstruction,
                        quantizer,
                    });
                    continue;
                }
                Step::Code {
                    picture,
                    last,
                    back,
                    depth,
                    leaf,
                } => (picture, last, back, depth, leaf),
            };
            let into = match level {
                None => right,
                Some(level) if !leaf => 2 + level,
                Some(_) => SCRATCH,
            };
            if let Some(place) = places.get_mut(picture) {
                *place = into;
            }
            let place = |p: usize| places.get(p).copied().unwrap_or(left);
            let spans = (
                last.map_or(picture + 1, |l| picture - l) as u8,
                back.map_or(0, |b| b - picture) as u8,
            );
            let (last, back) = (last.map_or(left, place), back.map(place));
            let shown = leaf || count == 1;
            let cdfs = self.between.cdfs.get(last).and_then(|c| c.as_deref());
            let cdfs = cdfs.filter(|_| encoder.carries_cdfs());
            let (l, b) = (last as u8, back.unwrap_or(last) as u8);
            let order = Order {
                hint: ((self.between.shown as usize + 1 + picture) & 127) as u8,
                show: shown,
                refresh: if leaf { 0 } else { 1 << into },
                slots: [l, l, l, l, b, b, b],
                primary: cdfs.map(|_| 0),
                two: back.is_some(),
                skip_mode: back.is_some() && knob("SM", 1) == 1,
            };
            let (scale, weight) = match (level, leaf) {
                (None, _) => (knob("QA", 100), 100),
                (_, false) => (knob("QM", 115), knob("LM", 100)),
                (_, true) => (knob("QL", 140), knob("LL", 100)),
            };
            let quantizer = scaled(depth, base, scale as f64 / 100.0);
            let placed = Places {
                last,
                back,
                into,
                referred: !leaf,
                order: Some(order),
                weight: weight as f64 / 100.0,
                spans,
            };
            let [y, u, v] = pictures.get(picture).ok_or(Error::Invalid {
                at: 0,
                what: "AV1 encoder group",
            })?;
            let of = Picture { y, u, v };
            let began = std::time::Instant::now();
            let (obus, saved, quantizer, reconstruction) = match self.lean.as_mut() {
                Some(Lean::Eight(kept)) => {
                    let (o, s, q) = encoder.encode_placed(&of, kept, cdfs, quantizer, &placed)?;
                    (o, s, q, encoder.cropped(kept, into))
                }
                Some(Lean::Ten(kept)) => {
                    let (o, s, q) = encoder.encode_placed(&of, kept, cdfs, quantizer, &placed)?;
                    (o, s, q, encoder.cropped(kept, into))
                }
                None => {
                    return Err(Error::Invalid {
                        at: 0,
                        what: "AV1 encoder reference planes",
                    });
                }
            };
            bits += obus.len() as f64 * 8.0;
            if knob("DBG", 0) == 1 {
                eprintln!(
                    "pic {} level {level:?} leaf {leaf} q {quantizer} ms {} bytes {}",
                    self.between.shown as usize + 1 + picture,
                    began.elapsed().as_micros(),
                    obus.len()
                );
            }
            if !leaf && let Some(slot) = self.between.cdfs.get_mut(into) {
                *slot = encoder.carries_cdfs().then(|| Box::new(saved));
            }
            pending.extend_from_slice(&obus);
            if shown {
                out.push(Encoded {
                    data: unit(&mut pending, true),
                    reconstruction,
                    quantizer,
                });
            } else if let Some(slot) = hidden.get_mut(picture) {
                *slot = Some((reconstruction, quantizer));
            }
        }
        if let Some(mut state) = state {
            let each = bits / count as f64;
            state.learn(false, base, each);
            for _ in 0..count {
                state.spend(false, self.key_interval, base, each);
            }
            self.rate = Some(state);
        }
        self.since_key = self.since_key.saturating_add(count as u32);
        self.between.shown += count as u32;
        self.between.left = right;
        Ok(out)
    }
}
