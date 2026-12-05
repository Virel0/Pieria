//! What one call decodes: a sync frame, or for E-AC-3 independent substream 0 (or the AC-3
//! frame that stands for it) with the dependent substreams after it, whose channels add to or
//! replace its own (E.2.8.2). The substreams of other programmes that follow are stepped over.

use pieria_core::Error;
use pieria_headers::ac3::{SyncFrame, channel_count, location, parse_syncframe};

use super::{BLOCKS, Blocks, Decoder, Frame, Gains, dialogue};
use crate::bits::{Bits, PADDING};
use crate::bsi::{self, Header};
use crate::crc::{crc16, first_part};
use crate::eac3::{self, Extra};
use crate::imdct::BLOCK;
use crate::layout::Layout;
use crate::mantissa::Dither;
use crate::state::{LFE, State};

/// The most substreams in a programme: independent substream 0 and eight dependent ones.
const PARTS: usize = 9;
/// The most channels one substream codes: five full-bandwidth and LFE.
const CODED: usize = 6;

/// Where each coded channel of a substream goes in the output, if it does.
type Slots = [Option<usize>; CODED];

/// The frames one call decodes.
pub(crate) struct Unit {
    /// Each substream of programme 0: where it starts in the data, and its header.
    parts: [Option<(usize, SyncFrame)>; PARTS],
    /// The bytes all the frames take, other programmes' included.
    pub(crate) len: usize,
}

impl Unit {
    /// Finds the frames that start `data`: a whole AC-3 or E-AC-3 frame, then any E-AC-3
    /// substreams that go with it, up to the next independent substream 0.
    pub(crate) fn find(data: &[u8]) -> Result<Self, Error> {
        let first = parse_syncframe(data)?;
        if let SyncFrame::Eac3(f) = first
            && (f.stream_type == 1 || f.substream_id != 0)
        {
            return Err(Error::Invalid {
                at: 2,
                what: "an E-AC-3 substream before independent substream 0",
            });
        }
        if first.size() > data.len() {
            return Err(Error::Truncated {
                at: data.len() as u64,
            });
        }
        let mut unit = Self {
            parts: [None; PARTS],
            len: first.size(),
        };
        if let Some(slot) = unit.parts.first_mut() {
            *slot = Some((0, first));
        }
        let mut count = 1;
        let mut programme_0 = true;
        while let Some(rest) = data.get(unit.len..).filter(|r| !r.is_empty()) {
            let truncated = Error::Truncated {
                at: data.len() as u64,
            };
            let next = match parse_syncframe(rest) {
                Ok(SyncFrame::Eac3(f)) if f.stream_type == 1 || f.substream_id != 0 => f,
                // A frame cut short may be a substream that belongs here.
                Err(Error::Truncated { .. }) if rest.starts_with(&[0x0b, 0x77]) => {
                    return Err(truncated);
                }
                _ if rest == [0x0b] => return Err(truncated),
                _ => break,
            };
            if next.size > rest.len() {
                return Err(truncated);
            }
            programme_0 &= next.stream_type == 1;
            if programme_0 {
                let slot = unit.parts.get_mut(count).ok_or(Error::Invalid {
                    at: unit.len as u64,
                    what: "an E-AC-3 programme of more than eight dependent substreams",
                })?;
                *slot = Some((unit.len, SyncFrame::Eac3(next)));
                count += 1;
            }
            unit.len += next.size;
        }
        Ok(unit)
    }

    /// The substreams of programme 0, in the stream's order.
    fn parts(&self) -> impl Iterator<Item = (usize, SyncFrame)> + '_ {
        self.parts.iter().map_while(|p| *p)
    }
}

impl Decoder {
    /// Decodes the frames of `unit`, which `data` starts with.
    pub(super) fn decode_unit(
        &mut self,
        data: &[u8],
        unit: &Unit,
    ) -> Result<(Frame<'_>, usize), Error> {
        // Every CRC first, so a damaged substream changes nothing.
        for (at, frame) in unit.parts() {
            check_crcs(data.get(at..at + frame.size()).unwrap_or_default(), &frame)?;
        }
        let (locations, slots) = map_channels(unit)?;
        let blocks = blocks(unit)?;
        if self.locations != Some(locations) {
            *self.delay = [[0.0; BLOCK]; super::MAX_CHANNELS];
            self.locations = Some(locations);
        }
        let len = blocks * BLOCK;
        self.samples
            .resize(channel_count(locations) as usize * len, 0.0);
        // A programme's last dependent substream carries the dynamic range words for all of it
        // (E.2.8.5), so it is decoded first.
        let count = unit.parts().count();
        let mut imposed = None;
        if count > 1
            && let Some((at, frame)) = unit.parts().last()
        {
            let slots = slots.get(count - 1).copied().unwrap_or_default();
            imposed = Some(self.substream(data, at, &frame, &slots, None, false)?.1);
        }
        let mut header = None;
        for (i, ((at, frame), slots)) in unit.parts().zip(slots).enumerate() {
            if count > 1 && i == count - 1 {
                continue;
            }
            let decoded = self.substream(data, at, &frame, &slots, imposed, i == 0)?;
            header = header.or(Some(decoded.0));
        }
        let header = header.ok_or(Error::Invalid {
            at: 0,
            what: "no independent substream",
        })?;
        let frame = Frame {
            audio: super::FloatBlock {
                sample_rate: header.sample_rate,
                channels: channel_count(locations) as u8,
                len,
                samples: &self.samples,
            },
            layout: header.layout,
            locations,
            dialnorm: dialogue(header.dialnorm[0]),
            dialnorm2: (header.layout.acmod == 0).then_some(dialogue(header.dialnorm[1])),
        };
        Ok((frame, unit.len))
    }

    /// Decodes the substream at `at` in `data` into the output channels `slots` name, with the
    /// gains `imposed` if given, and returns its header and the gains it applied. `first` marks
    /// the frame whose block positions are kept.
    fn substream(
        &mut self,
        data: &[u8],
        at: usize,
        frame: &SyncFrame,
        slots: &Slots,
        imposed: Option<Gains>,
        first: bool,
    ) -> Result<(Header, Gains), Error> {
        let size = frame.size();
        self.frame.clear();
        self.frame
            .extend_from_slice(data.get(at..at + size).unwrap_or_default());
        self.frame.extend_from_slice(&[0; PADDING]);
        let mut r = Bits::new(&self.frame, size);
        let (header, audfrm) = match frame {
            SyncFrame::Ac3(f) => (bsi::parse(f, &mut r)?, None),
            SyncFrame::Eac3(f) => {
                let (header, audfrm) = eac3::parse_header(f, &mut r)?;
                (header, Some(audfrm))
            }
        };
        let blocks = audfrm.as_ref().map_or(BLOCKS, |a| a.blocks);
        // Dither starts from the frame's CRC words: AC-3's two, or E-AC-3's one and the word
        // before it.
        let word = |at: usize| {
            let bytes = self.frame.get(at..).and_then(<[u8]>::first_chunk::<2>);
            bytes.map_or(0, |b| u16::from_be_bytes(*b))
        };
        let high = if audfrm.is_some() { size - 4 } else { 2 };
        let seed = u32::from(word(high)) << 16 | u32::from(word(size - 2));
        let full = header.layout.full_bandwidth();
        let mut b = Blocks {
            options: &self.options,
            header: &header,
            eac3: audfrm.as_ref().map(|a| (a, Extra::default())),
            state: &mut self.state,
            coefficients: &mut self.coefficients,
            planes: &mut self.planes,
            dither: Dither::new(seed),
            imposed,
            applied: [[1.0; 2]; BLOCKS],
        };
        *b.state = State::default();
        let len = blocks * BLOCK;
        for block in 0..blocks {
            if first && let Some(slot) = self.block_bits.get_mut(block) {
                *slot = r.position();
            }
            b.decode(&mut r, block)?;
            for (ch, slot) in slots.iter().enumerate() {
                let (Some(slot), Some(delay)) = (slot, slot.and_then(|s| self.delay.get_mut(s)))
                else {
                    continue;
                };
                let set = if ch == full { LFE } else { ch };
                let short = b.state.short.get(set).copied().unwrap_or(false);
                let Some(x) = b.coefficients.get(set) else {
                    continue;
                };
                let start = slot * len + block * BLOCK;
                let out = self
                    .samples
                    .get_mut(start..start + BLOCK)
                    .unwrap_or_default();
                self.imdct.run(x, short && set != LFE, delay, out);
            }
        }
        if first {
            self.block_bits
                .iter_mut()
                .skip(blocks)
                .for_each(|b| *b = r.position());
        }
        let applied = b.applied;
        Ok((header, applied))
    }
}

/// Checks a frame's CRCs: AC-3's two, over its first 5/8 and the rest (6.10.1), or E-AC-3's
/// one over the whole frame (E.2.2), the sync word left out.
fn check_crcs(bytes: &[u8], frame: &SyncFrame) -> Result<(), Error> {
    let size = bytes.len();
    let crc = |range: std::ops::Range<usize>| crc16(bytes.get(range).unwrap_or_default());
    match frame {
        SyncFrame::Ac3(_) => {
            let split = first_part(size);
            if crc(2..split) != 0 {
                return Err(Error::Invalid {
                    at: 2,
                    what: "an AC-3 frame whose first CRC doesn't match",
                });
            }
            if crc(split..size) != 0 {
                return Err(Error::Invalid {
                    at: (size - 2) as u64,
                    what: "an AC-3 frame whose second CRC doesn't match",
                });
            }
        }
        SyncFrame::Eac3(_) => {
            if size < 4 || crc(2..size) != 0 {
                return Err(Error::Invalid {
                    at: size.saturating_sub(2) as u64,
                    what: "an E-AC-3 frame whose CRC doesn't match",
                });
            }
        }
    }
    Ok(())
}

/// How many blocks the unit's frames have; they must agree.
fn blocks(unit: &Unit) -> Result<usize, Error> {
    let count = |f: &SyncFrame| match f {
        SyncFrame::Ac3(_) => BLOCKS,
        SyncFrame::Eac3(e) => usize::from(e.blocks),
    };
    let mut parts = unit.parts();
    let first = parts.next().map_or(BLOCKS, |(_, f)| count(&f));
    if parts.any(|(_, f)| count(&f) != first) {
        return Err(Error::Invalid {
            at: 0,
            what: "E-AC-3 substreams of a programme with different numbers of blocks",
        });
    }
    Ok(first)
}

/// The programme's channels as a location mask, and for each substream where its coded
/// channels go: each location to the last substream that codes it.
fn map_channels(unit: &Unit) -> Result<(u16, [Slots; PARTS]), Error> {
    let mut coded = [[None::<(u16, usize)>; CODED]; PARTS];
    let mut mask = 0u16;
    for ((_, frame), out) in unit.parts().zip(&mut coded) {
        *out = coded_channels(&frame)?;
        mask |= out.iter().flatten().fold(0, |m, &(bit, _)| m | bit);
    }
    let slot = |(bit, half): (u16, usize)| {
        let higher = u32::from(mask) & !((u32::from(bit) << 1) - 1);
        channel_count(higher as u16) as usize + half
    };
    let mut owner = [usize::MAX; super::MAX_CHANNELS];
    for (part, channels) in coded.iter().enumerate() {
        for &c in channels.iter().flatten() {
            if let Some(o) = owner.get_mut(slot(c)) {
                *o = part;
            }
        }
    }
    let mut slots = [[None; CODED]; PARTS];
    for (part, (channels, out)) in coded.iter().zip(&mut slots).enumerate() {
        for (c, s) in channels.iter().zip(out) {
            *s = c.map(slot).filter(|&s| owner.get(s).copied() == Some(part));
        }
    }
    Ok((mask, slots))
}

/// Each coded channel's location and which of a pair it is, in the order the frame codes them:
/// its custom channel map's (E.1.3.1.8), or its audio coding mode's, LFE last.
fn coded_channels(frame: &SyncFrame) -> Result<[Option<(u16, usize)>; CODED], Error> {
    let (layout, chanmap) = match frame {
        SyncFrame::Ac3(f) => (
            Layout {
                acmod: f.acmod,
                lfe: f.lfe,
            },
            None,
        ),
        SyncFrame::Eac3(f) => (
            Layout {
                acmod: f.acmod,
                lfe: f.lfe,
            },
            f.chanmap,
        ),
    };
    let mut out = [None; CODED];
    let Some(map) = chanmap else {
        for (slot, bit) in out.iter_mut().zip(layout.locations()) {
            *slot = Some((bit, 0));
        }
        return Ok(out);
    };
    let channels = (0..16).rev().map(|i| 1u16 << i).filter(|b| map & b != 0);
    let expanded = channels.flat_map(|bit| {
        let halves = if bit & location::PAIRS != 0 { 2 } else { 1 };
        (0..halves).map(move |half| (bit, half))
    });
    let mut count = 0;
    for c in expanded {
        let slot = out.get_mut(count).ok_or(MISMATCH)?;
        *slot = Some(c);
        count += 1;
    }
    if count != layout.channels() {
        return Err(MISMATCH);
    }
    Ok(out)
}

/// A custom channel map whose channels aren't those the frame codes.
const MISMATCH: Error = Error::Invalid {
    at: 4,
    what: "an E-AC-3 channel map that doesn't match the channels coded",
};
