//! [`Decoder`]: an H.264 stream taken a NAL unit at a time, decoded picture by picture, and the
//! pictures handed on in output order through the decoded picture buffer of `pieria-headers`.

use std::sync::Arc;

use pieria_core::Limits;
use pieria_headers::h264::{
    Dpb, MOST_SLOTS, Output, Pps, SliceHeader, Sps, parse_picture, parse_sequence, picture_ids,
    slice_pps_id,
};

use crate::error::{DecodeError, unsupported};
use crate::output::{Frame, Stats, nv12};
use crate::picture::Current;
use crate::recon::Coeffs;
use crate::store::Stored;

mod checks;
mod picture;

use picture::Pending;

/// NAL unit types (table 7-1).
const NON_IDR: u8 = 1;
const PARTITION_A: u8 = 2;
const PARTITION_C: u8 = 4;
const IDR: u8 = 5;
const SPS: u8 = 7;
const PPS: u8 = 8;
/// Types that begin a new access unit when they follow a picture's slices (7.4.1.2.3).
const ENDS_PICTURE: [u8; 11] = [6, 7, 8, 9, 10, 11, 14, 15, 16, 17, 18];
/// The largest parameter set IDs, plus one.
const SPS_IDS: usize = 32;
const PPS_IDS: usize = 256;

/// Where a decoded picture goes: a sink taking each frame in output order.
pub type Sink<'s> = dyn FnMut(&Frame<'_>) -> std::io::Result<()> + 's;

/// A parameter set as the stream last sent it: its NAL unit, to tell a repeat from a change,
/// and what it says.
#[derive(Debug, Clone)]
struct Kept<T> {
    nal: Vec<u8>,
    set: Arc<T>,
}

/// An H.264 stream being decoded on the processor. Give it each NAL unit in order, whole with
/// its header byte and without its start code, with [`Decoder::push`], then call
/// [`Decoder::finish`]; decoded pictures go to the sink given, in output order.
///
/// It decodes the Constrained Baseline, Baseline, Main and High profiles in frames at 8 bits
/// and 4:2:0. Field pictures, MBAFF frames, slice groups, data partitioning, SP and SI slices,
/// and other profiles, chroma formats and bit depths are refused as unsupported
/// (`Error::Unsupported`) as the first picture needing them begins. A stream may start
/// anywhere: slices before the parameter sets they name are skipped, and pictures referring to
/// pictures that aren't there predict from another picture instead, which is counted.
#[derive(Debug)]
pub struct Decoder {
    limits: Limits,
    sequences: Vec<Option<Kept<Sps>>>,
    pictures: Vec<Option<Kept<Pps>>>,
    dpb: Dpb,
    /// The last slice read, of the picture being decoded or of one being left out.
    last: Option<SliceHeader>,
    current: Option<Pending>,
    /// The picture in each slot.
    stores: Vec<Option<Stored>>,
    /// Whether each slot's picture was decoded, rather than filled for a gap: only decoded
    /// pictures are put out.
    decoded: [bool; MOST_SLOTS],
    /// For each slot filled for a gap in `frame_num`, that frame's `frame_num`.
    concealed: [Option<u32>; MOST_SLOTS],
    /// The tag given for the units pushed now, and each slot's picture's.
    tag: Option<u64>,
    tags: [Option<u64>; MOST_SLOTS],
    /// The slot of the last reference picture decoded.
    last_reference: Option<usize>,
    /// The grids of the picture being decoded, kept between pictures.
    work: Option<Current>,
    coeffs: Box<Coeffs>,
    /// A mid-grey picture that missing references stand for.
    grey: Option<Stored>,
    next_id: i32,
    out: Vec<u8>,
    stats: Stats,
}

impl Decoder {
    /// A decoder at the start of a stream; `limits` bound each picture's allocations and the
    /// parameter sets.
    pub fn new(limits: &Limits) -> Self {
        Self {
            limits: *limits,
            sequences: vec![None; SPS_IDS],
            pictures: vec![None; PPS_IDS],
            dpb: Dpb::new(),
            last: None,
            current: None,
            stores: vec![None; MOST_SLOTS],
            decoded: [false; MOST_SLOTS],
            concealed: [None; MOST_SLOTS],
            tag: None,
            tags: [None; MOST_SLOTS],
            last_reference: None,
            work: None,
            coeffs: Box::default(),
            grey: None,
            next_id: 0,
            out: Vec::new(),
            stats: Stats::default(),
        }
    }

    /// Tags the units pushed from now on with `tag`, such as the place of the frame of a file
    /// they came from: the pictures whose first slice they hold carry it when handed on.
    pub fn set_tag(&mut self, tag: Option<u64>) {
        self.tag = tag;
    }

    /// What the stream held besides its pictures, so far.
    pub fn stats(&self) -> Stats {
        self.stats
    }

    /// Takes the next NAL unit, whole with its header byte, handing pictures to `sink` as they
    /// are ready, in output order. Refuses a stream the decoder doesn't decode, and stops when
    /// the sink fails.
    pub fn push(&mut self, nal: &[u8], sink: &mut Sink<'_>) -> Result<(), DecodeError> {
        let Some(&header) = nal.first() else {
            return Ok(());
        };
        if header & 0x80 != 0 {
            return Ok(()); // forbidden_zero_bit: not a unit H.264 defines
        }
        let kind = header & 0x1F;
        if ENDS_PICTURE.contains(&kind) {
            self.end_picture(sink)?;
            self.last = None;
        }
        match kind {
            NON_IDR | IDR => self.slice(nal, sink),
            PARTITION_A..=PARTITION_C => Err(unsupported("H.264 data partitioning")),
            SPS => {
                self.sequence(nal);
                Ok(())
            }
            PPS => {
                self.picture_set(nal);
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// Ends the stream: decodes the last picture and hands on every picture still waiting.
    pub fn finish(&mut self, sink: &mut Sink<'_>) -> Result<(), DecodeError> {
        self.end_picture(sink)?;
        let flushed = self.dpb.flush();
        self.output(&flushed, sink)?;
        self.last = None;
        self.last_reference = None;
        self.concealed = [None; MOST_SLOTS];
        Ok(())
    }

    /// Keeps a sequence parameter set; a changed one replaces the old, and the picture
    /// parameter sets read under the old one are read again under it.
    fn sequence(&mut self, nal: &[u8]) {
        let Ok(sps) = parse_sequence(nal, &self.limits) else {
            return;
        };
        let id = usize::from(sps.seq_parameter_set_id);
        let Some(entry) = self.sequences.get_mut(id) else {
            return;
        };
        if entry.as_ref().is_some_and(|k| k.nal == nal) {
            return;
        }
        let set = Arc::new(sps);
        *entry = Some(Kept {
            nal: nal.to_vec(),
            set: Arc::clone(&set),
        });
        for kept in &mut self.pictures {
            let Some(k) = kept
                .as_ref()
                .filter(|k| usize::from(k.set.seq_parameter_set_id) == id)
            else {
                continue;
            };
            let again = parse_picture(&k.nal, &set, &self.limits).ok();
            *kept = again.map(|pps| Kept {
                nal: k.nal.clone(),
                set: Arc::new(pps),
            });
        }
    }

    /// Keeps a picture parameter set, read under the sequence parameter set it names.
    fn picture_set(&mut self, nal: &[u8]) {
        let Ok((id, sps_id)) = picture_ids(nal) else {
            return;
        };
        let Some(Some(sps)) = self.sequences.get(usize::from(sps_id)) else {
            return;
        };
        let Ok(pps) = parse_picture(nal, &sps.set, &self.limits) else {
            return;
        };
        let Some(entry) = self.pictures.get_mut(usize::from(id)) else {
            return;
        };
        if entry.as_ref().is_none_or(|k| k.nal != nal) {
            *entry = Some(Kept {
                nal: nal.to_vec(),
                set: Arc::new(pps),
            });
        }
    }

    /// The parameter sets a slice names, if the stream sent them.
    fn sets_for(&self, nal: &[u8]) -> Option<(Arc<Sps>, Arc<Pps>)> {
        let pps_id = slice_pps_id(nal).ok()?;
        let pps = self.pictures.get(usize::from(pps_id))?.as_ref()?;
        let sps = self
            .sequences
            .get(usize::from(pps.set.seq_parameter_set_id))?
            .as_ref()?;
        Some((Arc::clone(&sps.set), Arc::clone(&pps.set)))
    }

    /// Hands on the pictures `out` names, but any whose slot holds no decoded picture.
    fn output(&mut self, out: &[Output], sink: &mut Sink<'_>) -> Result<(), DecodeError> {
        for o in out {
            let slot = usize::from(o.slot);
            if self.decoded.get(slot) != Some(&true) {
                continue;
            }
            let Some(Some(stored)) = self.stores.get(slot) else {
                continue;
            };
            let crop = stored.crop;
            nv12(&stored.planes, crop, &mut self.out);
            let frame = Frame {
                size: [crop[2] as u32, crop[3] as u32],
                data: &self.out,
                order: o.order.picture(),
                tag: self.tags.get(slot).copied().flatten(),
            };
            sink(&frame).map_err(|e| DecodeError::Write(e.kind()))?;
            self.stats.frames += 1;
        }
        Ok(())
    }
}
