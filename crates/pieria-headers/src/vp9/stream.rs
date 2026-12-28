//! A VP9 stream a frame at a time: each frame's headers read against what earlier frames left,
//! its tiles checked, and the slot of a decoded picture buffer it goes in.

use pieria_bits::BitReader;
use pieria_core::Error;

use super::uncompressed::{Carried, Parsed, parse};
use super::{FrameHeader, NUM_REF_FRAMES, compressed};
use crate::invalid;

/// The most pictures a decoded picture buffer holds for VP9: one per reference slot, and the
/// frame being decoded.
pub const MOST_SLOTS: usize = NUM_REF_FRAMES + 1;

/// What a reference slot keeps of the frame stored in it (8.10).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RefFrame {
    /// `RefFrameWidth` and `RefFrameHeight`.
    pub size: [u32; 2],
    /// `RefSubsamplingX` and `RefSubsamplingY`.
    pub subsampling: [bool; 2],
    /// `RefBitDepth`.
    pub bit_depth: u8,
    /// The frame's `Profile`.
    pub profile: u8,
    /// The frame's `color_space`.
    pub color_space: u8,
}

/// Where a frame is decoded to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Decode {
    /// The picture buffer slot to decode into, below [`MOST_SLOTS`]: one no reference slot
    /// holds. A frame stored in no reference slot leaves it free once decoded, and the next
    /// frame may be decoded into it, so a frame shown must be read out before the next is
    /// decoded.
    pub slot: u8,
    /// The picture buffer slot of the frame each reference slot holds before this one; none
    /// where a slot holds nothing.
    pub pictures: [Option<u8>; NUM_REF_FRAMES],
}

/// What a frame asks of a decoder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Frame {
    /// Decode a frame, then show it if its header says so (`show_frame`).
    Decode {
        /// Its headers.
        header: Box<FrameHeader>,
        /// Where it goes.
        decode: Decode,
    },
    /// Show a frame decoded before (`show_existing_frame`).
    Show {
        /// The picture buffer slot holding it.
        slot: u8,
        /// What its reference slot keeps of it.
        stored: RefFrame,
    },
}

/// A VP9 stream being read. Give it each frame in decoding order, superframes split
/// ([`super::frames`]), with [`Stream::frame`].
///
/// A stream may start at any key frame: frames before the first are skipped. A frame refused
/// for any reason is a loss ([`Stream::lose`]): it may have refreshed reference slots, changed the
/// loop filter deltas or segmentation features, or updated a probability context or the
/// segmentation map a decoder keeps, none of which can be known or undone. So every reference
/// slot is emptied and each frame after it is refused, counted by [`Stream::lost_references`],
/// until the next key frame, which refreshes every slot and resets the rest: no frame is decoded
/// against a picture or state the loss left stale.
#[derive(Debug, Clone, Default)]
pub struct Stream {
    carried: Carried,
    /// The picture buffer slot each reference slot holds.
    pictures: [Option<u8>; NUM_REF_FRAMES],
    started: bool,
    skipped: u64,
    /// Whether a frame was lost since the last key frame.
    lost_since_key: bool,
    lost: u64,
    /// Whether a stream may start at an intra-only frame ([`Stream::start_at_intra_only`]).
    intra_only_starts: bool,
}

impl Stream {
    /// A stream at its start.
    pub fn new() -> Self {
        Self::default()
    }

    /// Lets the stream start at an intra-only frame as well as at a key frame (8.2): such a
    /// frame resets what a key frame resets but fills only the reference slots it names, so
    /// a frame after it that names another slot is refused as any frame naming an empty one.
    /// A decoder that keeps the frame contexts must take them as reset before such a start.
    pub fn start_at_intra_only(&mut self) {
        self.intra_only_starts = true;
    }

    /// The frames skipped before the first key frame.
    pub fn skipped_frames(&self) -> u64 {
        self.skipped
    }

    /// The frames refused after a loss, before the next key frame.
    pub fn lost_references(&self) -> u64 {
        self.lost
    }

    /// What reference slot `i` keeps, if it holds a frame.
    pub fn reference(&self, i: usize) -> Option<RefFrame> {
        self.carried.refs.get(i).copied().flatten()
    }

    /// Reads the frame `data`, all of it, and places it: None for a frame skipped before the
    /// first key frame. Refuses a frame that breaks the specification's rules, whose compressed
    /// header doesn't read, or whose tiles don't fit its data.
    pub fn frame(&mut self, data: &[u8]) -> Result<Option<Frame>, Error> {
        let starts = is_key(data) || (self.intra_only_starts && is_intra_only(data));
        if !self.started && !starts {
            self.skipped += 1;
            return Ok(None);
        }
        if self.lost_since_key && !is_key(data) {
            self.lost += 1;
            return Err(invalid(
                "a VP9 frame after a lost one, before the next key frame",
            ));
        }
        let read = self.read(data);
        if read.is_err() {
            self.lose();
        }
        read
    }

    /// Records a loss: a frame refused here, or one the caller couldn't hand on (a superframe
    /// index that doesn't fit). Every reference slot is emptied, and frames are refused until the
    /// next key frame.
    pub fn lose(&mut self) {
        self.carried.refs = [None; NUM_REF_FRAMES];
        self.pictures = [None; NUM_REF_FRAMES];
        self.lost_since_key = self.started;
    }

    /// [`Stream::frame`] for a frame read with nothing lost before it.
    fn read(&mut self, data: &[u8]) -> Result<Option<Frame>, Error> {
        let header = match parse(data, &self.carried)? {
            Parsed::Existing(i) => {
                let i = usize::from(i);
                let (Some(Some(slot)), Some(stored)) = (self.pictures.get(i), self.reference(i))
                else {
                    return Err(invalid("a VP9 frame showing an empty reference slot"));
                };
                return Ok(Some(Frame::Show {
                    slot: *slot,
                    stored,
                }));
            }
            Parsed::Coded(header) => header,
        };
        let mut header = header;
        let start = header.uncompressed_size as usize;
        let end = start + usize::from(header.compressed_size);
        let read = data
            .get(start..end)
            .ok_or(Error::Truncated {
                at: data.len() as u64,
            })
            .and_then(|compressed| compressed::parse(compressed, &header))
            .and_then(|modes| {
                check_tiles(data.get(end..).unwrap_or_default(), &header).map(|()| modes)
            });
        (header.tx_mode, header.reference_mode) = read?;
        let slot = (0..MOST_SLOTS as u8)
            .find(|s| !self.pictures.contains(&Some(*s)))
            .ok_or(invalid("no free VP9 picture slot"))?;
        let decode = Decode {
            slot,
            pictures: self.pictures,
        };
        self.store(&header, slot);
        Ok(Some(Frame::Decode { header, decode }))
    }

    /// Keeps what `h`, decoded into `slot`, leaves for later frames (7.2, 8.10).
    fn store(&mut self, h: &FrameHeader, slot: u8) {
        self.started = true;
        let c = &mut self.carried;
        if h.intra() {
            c.color = Some(h.color);
        }
        c.ref_deltas = h.loop_filter.ref_deltas;
        c.mode_deltas = h.loop_filter.mode_deltas;
        c.segmentation = h.segmentation;
        let stored = RefFrame {
            size: h.size,
            subsampling: h.color.subsampling,
            bit_depth: h.color.bit_depth,
            profile: h.profile,
            color_space: h.color.color_space,
        };
        if h.key_frame {
            self.lost_since_key = false;
        }
        for (i, (r, p)) in c.refs.iter_mut().zip(&mut self.pictures).enumerate() {
            if h.refresh_frame_flags & (1 << i) != 0 {
                *r = Some(stored);
                *p = Some(slot);
            }
        }
    }
}

/// Whether `data` starts with a key frame's header: `show_existing_frame` and `frame_type`
/// both 0.
fn is_key(data: &[u8]) -> bool {
    let r = &mut BitReader::new(data);
    let mut key = || -> Result<bool, Error> {
        r.skip_bits(2)?; // frame_marker
        let low = r.read_bit()?;
        let high = r.read_bit()?;
        if low && high {
            r.skip_bits(1)?;
        }
        Ok(!r.read_bit()? && !r.read_bit()?)
    };
    key().unwrap_or(false)
}

/// Whether `data` starts with an intra-only frame's header: a frame that isn't shown, isn't
/// a key frame and has `intra_only` set.
fn is_intra_only(data: &[u8]) -> bool {
    let r = &mut BitReader::new(data);
    let mut intra_only = || -> Result<bool, Error> {
        r.skip_bits(2)?; // frame_marker
        let low = r.read_bit()?;
        let high = r.read_bit()?;
        if low && high {
            r.skip_bits(1)?;
        }
        let coded = !r.read_bit()? && r.read_bit()? && !r.read_bit()?;
        r.skip_bits(1)?; // error_resilient_mode
        Ok(coded && r.read_bit()?)
    };
    intra_only().unwrap_or(false)
}

/// Checks the tiles of the frame `h` describes fill `data`, the bytes after its headers (6.4):
/// each tile but the last after its size, which must fit, and each tile with blocks at least a
/// byte long.
fn check_tiles(data: &[u8], h: &FrameHeader) -> Result<(), Error> {
    let [mi_cols, mi_rows] = h.mi_size();
    let (cols_log2, rows_log2) = (u32::from(h.tile_cols_log2), u32::from(h.tile_rows_log2));
    let (cols, rows) = (1u32 << cols_log2, 1u32 << rows_log2);
    let mut rest = data;
    for row in 0..rows {
        let rows_empty =
            tile_offset(row, mi_rows, rows_log2) == tile_offset(row + 1, mi_rows, rows_log2);
        for col in 0..cols {
            let empty = rows_empty
                || tile_offset(col, mi_cols, cols_log2) == tile_offset(col + 1, mi_cols, cols_log2);
            let last = row == rows - 1 && col == cols - 1;
            let size = if last {
                rest.len()
            } else {
                let (Some(size), Some(after)) = (rest.get(..4), rest.get(4..)) else {
                    return Err(invalid("a VP9 tile size past the frame's end"));
                };
                rest = after;
                let size = <[u8; 4]>::try_from(size).unwrap_or_default();
                usize::try_from(u32::from_be_bytes(size)).unwrap_or(usize::MAX)
            };
            if size > rest.len() || (size == 0 && !empty) {
                return Err(invalid("a VP9 tile that doesn't fit its frame"));
            }
            rest = rest.get(size..).unwrap_or_default();
        }
    }
    Ok(())
}

/// `get_tile_offset` (6.4.1).
fn tile_offset(tile: u32, mis: u32, log2: u32) -> u32 {
    let sbs = mis.div_ceil(8);
    let offset = ((u64::from(tile) * u64::from(sbs)) >> log2) << 3;
    u32::try_from(offset.min(u64::from(mis))).unwrap_or(mis)
}
