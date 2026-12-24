//! An AV1 stream a temporal unit at a time (AV1 specification 7.4, 7.5, 7.20 and 7.21): the
//! sequence header in force, frame headers with their tile groups, the reference slots, the
//! frames shown, and the slots of a GPU's decoded picture buffer the frames go in.

use pieria_core::{Error, Limits};

use super::frame::{FilmGrain, FrameHeader, FrameType, parse_any_size, parse_frame_header};
use super::obu::{Obu, kind, obus_within};
use super::refs::{NUM_REF_FRAMES, REFS_PER_FRAME, RefFrame, Refs};
use super::sequence::SequenceHeader;
use super::tile_group::Tile;
use crate::invalid;

mod parts;

use parts::{Start, add_tiles, peek, same_bits, without_models};

/// The most pictures a decoded picture buffer holds for AV1: one per reference slot, and the
/// frame being decoded.
pub const MOST_SLOTS: usize = NUM_REF_FRAMES + 1;

/// What a frame header and its tile groups ask of a decoder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    /// Its uncompressed header.
    pub header: FrameHeader,
    /// Where its frame header OBU or frame OBU starts, in bytes from the start of the
    /// temporal unit (Vulkan Video's `frameHeaderOffset`).
    pub header_offset: usize,
    /// Its tiles, in order, across its tile groups; none for `show_existing_frame`.
    pub tiles: Vec<Tile>,
    /// How to decode it, unless it shows a frame decoded before.
    pub decode: Option<Decode>,
    /// The frame put out, if it shows one.
    pub shown: Option<Shown>,
}

/// Where a frame is decoded to and what it refers to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decode {
    /// The picture buffer slot to decode into, below [`MOST_SLOTS`]: one no reference slot
    /// holds. A frame shown and stored in no reference slot leaves its picture buffer slot free
    /// as soon as it is put out, and the next frame may be decoded into that same slot, so the
    /// caller must use the samples of each frame put out before decoding the next frame.
    pub slot: u8,
    /// The picture buffer slot of each of `LAST_FRAME` to `ALTREF_FRAME`; none for an intra
    /// frame.
    pub references: Option<[u8; REFS_PER_FRAME]>,
    /// Every frame the reference slots hold before this one, once each, with its picture
    /// buffer slot.
    pub stored: Vec<(u8, RefFrame)>,
    /// The picture buffer slot of the frame each reference slot holds before this one, as
    /// [`Stream::pictures`] gives them; none where a slot holds nothing.
    pub pictures: [Option<u8>; NUM_REF_FRAMES],
}

/// A frame put out: the current one (`show_frame`) or one decoded before
/// (`show_existing_frame`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    /// The picture buffer slot holding it.
    pub slot: u8,
    /// Its `frame_type`.
    pub frame_type: FrameType,
    /// Its `OrderHint`.
    pub order_hint: u8,
    /// Its width after superres upscaling, `UpscaledWidth`.
    pub width: u32,
    /// Its `FrameHeight`.
    pub height: u32,
    /// Its `RenderWidth` and `RenderHeight`.
    pub render_size: (u32, u32),
    /// The film grain to add to it on output.
    pub film_grain: FilmGrain,
}

/// A frame header waiting for the rest of its tile groups.
struct Pending {
    frame: Frame,
    /// The bytes of the header's payload that hold its uncompressed header, to compare
    /// redundant copies with.
    header: Vec<u8>,
    next_tile: u16,
}

/// What a stream keeps from one temporal unit to the next. A temporal unit is read whole or
/// not at all: refused, it leaves this as it was before it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct State {
    sequence: Option<SequenceHeader>,
    refs: Refs,
    /// The picture buffer slot of the frame each reference slot holds.
    pictures: [Option<u8>; NUM_REF_FRAMES],
    /// Whether a key frame has been read, so frames may be decoded.
    started: bool,
    /// Whether the stream started at a key frame not shown (a delayed random access point),
    /// and waits for the frame showing it (a key frame dependent recovery point, 7.6.2).
    recovering: bool,
    /// The frames skipped so far.
    skipped: u64,
}

/// An AV1 stream, fed a temporal unit at a time. Frames before the first key frame are skipped,
/// as a random access starts, and after a key frame that isn't shown, those up to the frame
/// that shows it; so are OBUs outside the operating point chosen, the first unless
/// [`Stream::operating_point`] says otherwise.
#[derive(Default)]
pub struct Stream {
    /// Which operating point to decode (`choose_operating_point( )`), 0 by default: the first
    /// the sequence header lists, which the specification asks decoders to prefer.
    pub operating_point: usize,
    /// Whether to take frames larger than the sequence header's largest, which 6.8.4 forbids
    /// and SVT-AV1 writes with superres where a side isn't a multiple of 8. Off by default:
    /// they are refused, as a GPU's pictures are made at the sequence's largest size.
    pub larger_frames: bool,
    state: State,
    pending: Option<Pending>,
    /// Whether the temporal unit being read has shown a frame, which must be its last.
    shown: bool,
    /// Whether the last frame header was skipped, and its tile groups with it.
    skipping: bool,
    /// Whether the temporal unit being read has held a frame header, after which its sequence
    /// header may not change.
    framed: bool,
}

impl Stream {
    /// A stream with no sequence header yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// The sequence header in force, if one has come.
    pub fn sequence(&self) -> Option<&SequenceHeader> {
        self.state.sequence.as_ref()
    }

    /// The reference slots.
    pub fn refs(&self) -> &Refs {
        &self.state.refs
    }

    /// The picture buffer slot of the frame each reference slot holds.
    pub fn pictures(&self) -> [Option<u8>; NUM_REF_FRAMES] {
        self.state.pictures
    }

    /// How many frames have been skipped: before the first key frame, and between a key frame
    /// not shown and the frame that shows it.
    pub fn skipped_frames(&self) -> u64 {
        self.state.skipped
    }

    /// Reads the OBUs of a temporal unit, `data` in the low overhead bitstream format (an MP4
    /// or Matroska sample, or a unit [`super::temporal_units`] split out), returning its frames
    /// in decoding order. Each temporal unit of a stream without layers shows one frame.
    pub fn temporal_unit(&mut self, data: &[u8], limits: &Limits) -> Result<Vec<Frame>, Error> {
        let obus = obus_within(data, limits)?;
        self.obus(&obus, limits)
    }

    /// Reads the OBUs of a temporal unit split out already, as [`super::annex_b`] gives them,
    /// returning its frames in decoding order. Offsets are counted as the OBUs count them. A
    /// unit is read whole or not at all: refused, it leaves the stream as it was before it, its
    /// frames returned to no one and stored nowhere.
    pub fn obus(&mut self, obus: &[Obu<'_>], limits: &Limits) -> Result<Vec<Frame>, Error> {
        let before = self.state.clone();
        let result = self.unit(obus, limits);
        self.pending = None;
        (self.shown, self.skipping, self.framed) = (false, false, false);
        if result.is_err() {
            self.state = before;
        }
        result
    }

    /// The frames of a temporal unit.
    fn unit(&mut self, obus: &[Obu<'_>], limits: &Limits) -> Result<Vec<Frame>, Error> {
        let mut frames = Vec::new();
        for obu in obus {
            if let Some(frame) = self.obu(obu, limits)? {
                frames.push(frame);
            }
        }
        if self.pending.is_some() {
            return Err(invalid(
                "a temporal unit ending before its frame's last tile",
            ));
        }
        Ok(frames)
    }

    /// One OBU, and the frame it completes, if any.
    fn obu(&mut self, obu: &Obu<'_>, limits: &Limits) -> Result<Option<Frame>, Error> {
        match obu.obu_type {
            kind::SEQUENCE_HEADER => {
                self.sequence_header(obu)?;
                return Ok(None);
            }
            kind::TEMPORAL_DELIMITER => {
                if self.pending.take().is_some() {
                    return Err(invalid("a temporal delimiter before a frame's last tile"));
                }
                return Ok(None);
            }
            kind::FRAME_HEADER | kind::FRAME | kind::REDUNDANT_FRAME_HEADER | kind::TILE_GROUP => {}
            _ => return Ok(None),
        }
        self.framed |= matches!(obu.obu_type, kind::FRAME_HEADER | kind::FRAME);
        let Some(seq) = self.state.sequence.as_ref() else {
            return Err(invalid("a frame before any sequence header"));
        };
        let idc = seq
            .operating_points
            .get(self.operating_point)
            .map_or(0, |p| p.operating_point_idc);
        if idc != 0 && obu.has_extension {
            let in_temporal = (idc >> obu.temporal_id) & 1 == 1;
            let in_spatial = (idc >> (u32::from(obu.spatial_id) + 8)) & 1 == 1;
            if !in_temporal || !in_spatial {
                return Ok(None);
            }
        }
        match obu.obu_type {
            kind::REDUNDANT_FRAME_HEADER => self.redundant(obu).map(|()| None),
            kind::TILE_GROUP => self.tile_group(obu, limits),
            _ => self.frame_header(obu, limits),
        }
    }

    /// A sequence header: kept, for the frames after it. Only the base operating point's
    /// single spatial layer is decoded: an operating point with more is refused.
    fn sequence_header(&mut self, obu: &Obu<'_>) -> Result<(), Error> {
        let seq = super::parse_sequence(obu.payload)?;
        let point = seq
            .operating_points
            .get(self.operating_point)
            .ok_or(Error::Unsupported {
                at: 0,
                what: "an operating point the sequence header doesn't list",
            })?;
        if point.operating_point_idc >> 9 != 0 {
            return Err(Error::Unsupported {
                at: 0,
                what: "an AV1 operating point of more than one spatial layer",
            });
        }
        // A sequence header that changes more than its decoder model starts a new coded
        // video sequence (7.5), whose first frame is a key frame: what came before is dropped.
        let changed = self
            .state
            .sequence
            .as_ref()
            .is_none_or(|old| without_models(old) != without_models(&seq));
        if changed {
            if self.pending.is_some() {
                return Err(invalid("a new sequence header before a frame's last tile"));
            }
            // A new coded video sequence starts a temporal unit.
            if self.framed {
                return Err(invalid(
                    "a new sequence header after a frame of its temporal unit",
                ));
            }
            self.state.refs = Refs::default();
            self.state.pictures = [None; NUM_REF_FRAMES];
            (self.state.started, self.state.recovering) = (false, false);
        }
        self.state.sequence = Some(seq);
        Ok(())
    }

    /// A frame header OBU or frame OBU, and its frame if it needs no more tile groups.
    fn frame_header(&mut self, obu: &Obu<'_>, limits: &Limits) -> Result<Option<Frame>, Error> {
        if self.pending.is_some() {
            return Err(invalid("a frame header before the last one's last tile"));
        }
        // 7.5: the frame a temporal unit shows is its last.
        if self.shown {
            return Err(invalid("a frame after the frame its temporal unit shows"));
        }
        let Some(seq) = self.state.sequence.as_ref() else {
            return Err(invalid("a frame before any sequence header"));
        };
        let start = peek(obu.payload, seq)?;
        self.shown = start.shown;
        self.skipping = self.skips(&start);
        if self.skipping {
            self.state.skipped = self.state.skipped.saturating_add(1);
            return Ok(None);
        }
        let parse = if self.larger_frames {
            parse_any_size
        } else {
            parse_frame_header
        };
        let header = parse(
            obu.payload,
            seq,
            &self.state.refs,
            obu.temporal_id,
            obu.spatial_id,
        )?;
        if !self.state.started && !header.show_frame {
            self.state.recovering = true;
        }
        if header.show_existing_frame && obu.obu_type == kind::FRAME {
            return Err(invalid("a frame OBU with show_existing_frame"));
        }
        let header_bytes = usize::try_from(header.header_bits.div_ceil(8)).unwrap_or(usize::MAX);
        let mut pending = Pending {
            frame: Frame {
                header,
                header_offset: obu.offset,
                tiles: Vec::new(),
                decode: None,
                shown: None,
            },
            header: obu
                .payload
                .get(..header_bytes)
                .unwrap_or(obu.payload)
                .to_vec(),
            next_tile: 0,
        };
        if pending.frame.header.show_existing_frame {
            return Ok(Some(self.finish(pending.frame)));
        }
        if obu.obu_type == kind::FRAME {
            let rest = obu.payload.get(header_bytes..).unwrap_or_default();
            let at = obu.payload_offset + header_bytes;
            add_tiles(&mut pending, rest, at, true, limits)?;
        }
        self.pending = Some(pending);
        Ok(self.complete())
    }

    /// A tile group OBU of the pending frame, and the frame if it was its last.
    fn tile_group(&mut self, obu: &Obu<'_>, limits: &Limits) -> Result<Option<Frame>, Error> {
        let Some(pending) = self.pending.as_mut() else {
            if self.skipping || !self.state.started {
                return Ok(None);
            }
            return Err(invalid("a tile group without a frame header"));
        };
        add_tiles(pending, obu.payload, obu.payload_offset, false, limits)?;
        Ok(self.complete())
    }

    /// The pending frame, once it has all its tiles.
    fn complete(&mut self) -> Option<Frame> {
        let all = self
            .pending
            .as_ref()
            .is_some_and(|p| u32::from(p.next_tile) == p.frame.header.tile_info.num_tiles());
        if !all {
            return None;
        }
        let pending = self.pending.take()?;
        Some(self.finish(pending.frame))
    }

    /// A redundant frame header: a copy of the pending frame's header.
    fn redundant(&mut self, obu: &Obu<'_>) -> Result<(), Error> {
        let Some(pending) = self.pending.as_ref() else {
            if self.skipping || !self.state.started {
                return Ok(());
            }
            return Err(invalid("a redundant frame header without a frame header"));
        };
        if !same_bits(
            &pending.header,
            obu.payload,
            pending.frame.header.header_bits,
        ) {
            return Err(invalid("a redundant frame header unlike the frame header"));
        }
        Ok(())
    }

    /// Stores a frame whose data is all read: the decode frame wrapup process (7.4).
    fn finish(&mut self, mut frame: Frame) -> Frame {
        self.state.started = true;
        let h = &frame.header;
        if h.show_existing_frame {
            let idx = usize::from(h.frame_to_show_map_idx) % NUM_REF_FRAMES;
            let slot = self.state.pictures.get(idx).copied().flatten().unwrap_or(0);
            let shown = self.state.refs.slot(h.frame_to_show_map_idx);
            frame.shown = Some(Shown {
                slot,
                frame_type: shown.frame_type,
                order_hint: shown.order_hint,
                width: shown.upscaled_width,
                height: shown.frame_height,
                render_size: (shown.render_width, shown.render_height),
                film_grain: h.film_grain.clone(),
            });
            if h.frame_type == FrameType::Key {
                self.state.pictures = [Some(slot); NUM_REF_FRAMES];
                self.state.recovering = false;
            }
        } else {
            let decode = self.decode(h);
            let slot = decode.slot;
            if h.show_frame {
                frame.shown = Some(Shown {
                    slot,
                    frame_type: h.frame_type,
                    order_hint: h.order_hint,
                    width: h.size.upscaled_width,
                    height: h.size.frame_height,
                    render_size: (h.size.render_width, h.size.render_height),
                    film_grain: h.film_grain.clone(),
                });
            }
            if h.frame_type == FrameType::Key && h.show_frame {
                self.state.recovering = false;
            }
            for (i, picture) in self.state.pictures.iter_mut().enumerate() {
                if (h.refresh_frame_flags >> i) & 1 == 1 {
                    *picture = Some(slot);
                }
            }
            frame.decode = Some(decode);
        }
        if let Some(seq) = self.state.sequence.as_ref() {
            self.state.refs.update(&frame.header, seq);
        }
        frame
    }

    /// Whether to skip a frame: before the first key frame, as a random access starts; and
    /// while the stream waits for the frame showing the key frame it started at, every frame
    /// but key frames and that one (7.6.3 leaves those between to the application).
    fn skips(&self, start: &Start) -> bool {
        if !self.state.started {
            return !start.key;
        }
        if !self.state.recovering || start.key {
            return false;
        }
        let shows_key = start.existing.is_some_and(|idx| {
            let slot = self.state.refs.slot(idx);
            slot.valid && slot.frame_type == FrameType::Key
        });
        !shows_key
    }

    /// The picture buffer slots a frame to decode uses: a free one for it, and its references'.
    fn decode(&self, h: &FrameHeader) -> Decode {
        let mut stored: Vec<(u8, RefFrame)> = Vec::new();
        for (picture, slot) in self.state.pictures.iter().zip(&self.state.refs.slots) {
            if let Some(p) = *picture
                && slot.valid
                && stored.iter().all(|(q, _)| *q != p)
            {
                stored.push((p, slot.clone()));
            }
        }
        let held = |s: u8| self.state.pictures.contains(&Some(s));
        let slot = (0..).take(MOST_SLOTS).find(|&s| !held(s)).unwrap_or(0);
        let references = (!h.is_intra()).then(|| {
            h.ref_frame_idx.map(|idx| {
                let i = usize::from(idx) % NUM_REF_FRAMES;
                self.state.pictures.get(i).copied().flatten().unwrap_or(0)
            })
        });
        Decode {
            slot,
            references,
            stored,
            pictures: self.state.pictures,
        }
    }
}

#[cfg(test)]
mod tests;
