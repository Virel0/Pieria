//! HEVC's decoded picture buffer, as a decoder handing pictures to a GPU must keep it (ITU-T
//! H.265, clauses 8.1.3, 8.3.2 to 8.3.4 and C.5.2): Vulkan Video and VA-API decode a picture's
//! samples, but leave it to the application to say which stored pictures it refers to, in which
//! slots, and to put the decoded pictures out in order.
//!
//! [`Dpb`] is driven a picture at a time: [`Dpb::begin_picture`] with its first slice segment
//! header, [`Dpb::lists`] for each slice, [`Dpb::end_picture`] once its slices are decoded, and
//! [`Dpb::flush`] at the end of the stream or of a coded video sequence. Each picture gets a
//! slot, an index below [`slot_count`] that stays its own while it is stored; pictures leave
//! the buffer, freeing their slots, once output and no longer used for reference.

use pieria_core::Error;

use super::poc::PicOrderCntState;
use super::slice::SliceHeader;
use super::sps::Sps;
use super::unit::NalHeader;
use crate::invalid;

mod lists;
mod output;
mod rps;

/// The most slots a stream can need: 16 pictures, the most `sps_max_dec_pic_buffering_minus1`
/// allows with the current one among them, and one spare.
pub const MOST_SLOTS: usize = 17;

/// The slots a sequence needs: its buffer (`sps_max_dec_pic_buffering_minus1` + 1 of the
/// highest sub-layer, the current picture included) and one spare, for the pictures 8.3.3
/// makes up where a stream starts at a CRA or BLA picture.
pub fn slot_count(sps: &Sps) -> usize {
    (usize::from(sps.highest_ordering().max_dec_pic_buffering_minus1) + 2).min(MOST_SLOTS)
}

/// A stored picture used for reference, as Vulkan Video's reference slots and VA-API's
/// `ReferenceFrames` describe them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reference {
    /// Its slot.
    pub slot: u8,
    /// `PicOrderCntVal`.
    pub poc: i32,
    /// Whether it is marked "used for long-term reference" rather than short-term.
    pub long_term: bool,
    /// Whether 8.3.3 made it up for a picture missing where the stream started (at a CRA or
    /// BLA picture), with no samples decoded into its slot: H.265 has them all mid-grey
    /// (8.3.3.2), and no picture that is put out uses them.
    pub generated: bool,
}

/// The current picture's reference picture set (8.3.2) as slots: None is "no reference
/// picture", where the picture the set names isn't stored.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RefPicSet {
    /// `RefPicSetStCurrBefore`: short-term, before the picture in output order, which it may
    /// use.
    pub st_curr_before: Vec<Option<u8>>,
    /// `RefPicSetStCurrAfter`: short-term, after it.
    pub st_curr_after: Vec<Option<u8>>,
    /// `RefPicSetStFoll`: short-term, kept for later pictures only.
    pub st_foll: Vec<Option<u8>>,
    /// `RefPicSetLtCurr`: long-term, which it may use.
    pub lt_curr: Vec<Option<u8>>,
    /// `RefPicSetLtFoll`: long-term, kept for later pictures only.
    pub lt_foll: Vec<Option<u8>>,
}

impl RefPicSet {
    /// `NumPicTotalCurr`: the pictures the current one may refer to.
    pub fn num_pic_total_curr(&self) -> usize {
        self.st_curr_before.len() + self.st_curr_after.len() + self.lt_curr.len()
    }
}

/// A picture begun with [`Dpb::begin_picture`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    /// The slot to decode it into.
    pub slot: u8,
    /// `PicOrderCntVal` (8.3.1).
    pub poc: i32,
    /// `NoRaslOutputFlag` of an IRAP picture: it starts a coded video sequence, and the RASL
    /// pictures after it are skipped. False for other pictures.
    pub no_rasl_output: bool,
    /// `PicOutputFlag`: whether it will be put out.
    pub output_flag: bool,
    /// Its reference picture set.
    pub rps: RefPicSet,
    /// Every stored picture used for reference after its set was applied: those of the set
    /// that are stored, generated ones included.
    pub references: Vec<Reference>,
    /// Pictures put out in beginning it, in output order: see [`Output`].
    pub output: Vec<Output>,
}

/// One entry of a reference picture list: the picture in a slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ListEntry {
    /// The slot it is stored in.
    pub slot: u8,
    /// Whether it is a long-term reference (from `RefPicSetLtCurr`).
    pub long_term: bool,
}

/// A slice's reference picture lists, `RefPicList0` and `RefPicList1` (8.3.4), each as long as
/// the slice's active references. An entry is None where its picture isn't stored.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RefLists {
    /// List 0, empty in I slices.
    pub l0: Vec<Option<ListEntry>>,
    /// List 1, empty but in B slices.
    pub l1: Vec<Option<ListEntry>>,
}

/// A decoded picture to put out (C.5.2.4), in output order. Its slot may go to the next
/// picture begun, so use its samples before decoding into that slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Output {
    /// Its slot.
    pub slot: u8,
    /// `PicOrderCntVal`.
    pub poc: i32,
}

/// The sequence's values the buffer works with, and those whose change starts a new buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Params {
    /// `sps_max_dec_pic_buffering_minus1` of the highest sub-layer.
    buffering_minus1: u8,
    /// `sps_max_num_reorder_pics`.
    reorder: u8,
    /// `SpsMaxLatencyPictures`, if limited.
    latency: Option<u64>,
    /// `MaxPicOrderCntLsb`.
    max_lsb: u32,
    slots: usize,
}

impl Params {
    fn new(sps: &Sps) -> Self {
        let o = sps.highest_ordering();
        Self {
            buffering_minus1: o.max_dec_pic_buffering_minus1,
            reorder: o.max_num_reorder_pics,
            latency: o.max_latency_pictures(),
            max_lsb: sps.max_pic_order_cnt_lsb(),
            slots: slot_count(sps),
        }
    }
}

/// How a stored picture is marked (8.3.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Marking {
    ShortTerm,
    LongTerm,
}

/// One slot's picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Store {
    poc: i32,
    marking: Option<Marking>,
    /// "Needed for output".
    needed_for_output: bool,
    /// `PicLatencyCount`.
    latency: u64,
    generated: bool,
    /// False while it is the picture being decoded, which isn't yet in the buffer's count.
    in_dpb: bool,
}

/// The picture between [`Dpb::begin_picture`] and [`Dpb::end_picture`].
#[derive(Debug, Clone, PartialEq, Eq)]
struct Current {
    slot: usize,
    nal: NalHeader,
    lsb: u32,
    output_flag: bool,
    rps: RefPicSet,
}

/// The decoded picture buffer of one HEVC stream: the pictures kept for reference or output,
/// each in a slot, their marking by each picture's reference picture set (8.3.2), the pictures
/// made up for those missing where a stream starts at a CRA or BLA picture (8.3.3), each slice's
/// reference lists (8.3.4), and output in order (C.5.2's "bumping").
///
/// A stream may start at any picture, as a cut or a broadcast does: pictures before its first
/// IRAP picture, and the RASL pictures of an IRAP picture that starts a sequence, are skipped.
/// Nothing it holds grows with the stream: at most [`MOST_SLOTS`] pictures and lists of 15. A
/// call that fails leaves the buffer as it was before it, and a picture whose end fails is
/// dropped, neither stored nor output.
#[derive(Debug, Clone, Default)]
pub struct Dpb {
    stores: [Option<Store>; MOST_SLOTS],
    active: Option<Params>,
    counts: PicOrderCntState,
    /// Whether a picture has been begun since the start, the last flush or the last end of
    /// sequence: an IRAP picture with none before it has `NoRaslOutputFlag` set.
    started: bool,
    /// `NoRaslOutputFlag` of the IRAP picture the next pictures are associated with; None
    /// before the first.
    irap_no_rasl_output: Option<bool>,
    current: Option<Current>,
}

impl Dpb {
    /// An empty buffer for the start of a stream.
    pub fn new() -> Self {
        Self::default()
    }

    /// Begins the picture whose first slice segment header is `slice`, under `sps`: works out
    /// its order count and reference picture set, marks the stored pictures by it, makes up
    /// those 8.3.3 asks for, puts out pictures to make room, and gives it a slot. Pictures put
    /// out come in [`Picture::output`].
    ///
    /// Gives None, and nothing changes, for a picture to skip: one before the stream's first
    /// IRAP picture, or a RASL picture of an IRAP picture that started a sequence. Its slices
    /// aren't decoded, and no [`Dpb::end_picture`] follows.
    ///
    /// Refused: a picture begun before the last one ended, or by a slice segment that isn't its
    /// first; a sequence parameter set whose buffer differs from the last one's within a coded
    /// video sequence; counts outside 32 bits or one a stored picture already has; no free slot.
    pub fn begin_picture(
        &mut self,
        sps: &Sps,
        slice: &SliceHeader,
    ) -> Result<Option<Picture>, Error> {
        if self.current.is_some() {
            return Err(invalid("a picture begun before the last one ended"));
        }
        if !slice.first_slice_segment_in_pic {
            return Err(invalid(
                "a picture begun by a slice segment other than its first",
            ));
        }
        let saved = self.clone();
        let result = self.begin(sps, slice);
        if result.is_err() {
            *self = saved;
        }
        result
    }

    fn begin(&mut self, sps: &Sps, slice: &SliceHeader) -> Result<Option<Picture>, Error> {
        let nal = slice.nal;
        let no_rasl_output = nal.is_irap() && (nal.is_idr() || nal.is_bla() || !self.started);
        match self.irap_no_rasl_output {
            _ if nal.is_irap() => self.irap_no_rasl_output = Some(no_rasl_output),
            None => return Ok(None),
            Some(true) if nal.is_rasl() => return Ok(None),
            Some(_) => {}
        }
        let params = Params::new(sps);
        match self.active {
            Some(active) if !no_rasl_output && active != params => {
                return Err(invalid(
                    "a sequence parameter set changing the buffer within a coded video sequence",
                ));
            }
            _ => self.active = Some(params),
        }
        let poc = self.counts.next(sps, slice, no_rasl_output)?;
        let starts = nal.is_irap() && no_rasl_output;
        if !starts && self.stored().any(|(_, s)| s.poc == poc) {
            return Err(invalid(
                "a picture order count a stored picture already has",
            ));
        }
        let mut output = Vec::new();
        let rps = self.apply_rps(sps, slice, poc, no_rasl_output, &mut output)?;
        let slot = self
            .free_slot()
            .ok_or(invalid("no free slot for a picture"))?;
        if let Some(entry) = self.stores.get_mut(slot) {
            *entry = Some(Store {
                poc,
                marking: None,
                needed_for_output: false,
                latency: 0,
                generated: false,
                in_dpb: false,
            });
        }
        self.started = true;
        self.current = Some(Current {
            slot,
            nal,
            lsb: slice.slice_pic_order_cnt_lsb,
            output_flag: slice.pic_output_flag,
            rps: rps.clone(),
        });
        Ok(Some(Picture {
            slot: slot_number(slot),
            poc,
            no_rasl_output,
            output_flag: slice.pic_output_flag,
            rps,
            references: self.references(),
            output,
        }))
    }

    /// Ends the picture begun: marks it "used for short-term reference" and stores it, then
    /// puts out what C.5.2.3 asks for, giving those pictures in output order.
    pub fn end_picture(&mut self) -> Result<Vec<Output>, Error> {
        let Some(current) = self.current.take() else {
            return Err(invalid("a picture ended without being begun"));
        };
        let mut output = Vec::new();
        self.store_current(&current, &mut output);
        Ok(output)
    }

    /// Puts out every picture still waiting, in order, and empties the buffer, at the end of
    /// the stream; a picture begun and not ended is dropped. The next picture starts afresh, as
    /// a stream's first does.
    pub fn flush(&mut self) -> Vec<Output> {
        if let Some(current) = self.current.take()
            && let Some(entry) = self.stores.get_mut(current.slot)
        {
            *entry = None;
        }
        let mut output = Vec::new();
        while self.bump(&mut output) {}
        *self = Self::default();
        output
    }

    /// Takes an end of sequence NAL unit: the next picture, which must be an IRAP picture
    /// (pictures before one are skipped), starts a coded video sequence with
    /// `NoRaslOutputFlag` set. The pictures still waiting stay until it begins: a CRA picture
    /// then drops them unseen, as C.5.2.2 says and ffmpeg does, and an IDR or BLA picture puts
    /// them out unless it sets `no_output_of_prior_pics_flag`.
    pub fn end_of_sequence(&mut self) {
        self.started = false;
        self.irap_no_rasl_output = None;
    }

    /// The stored pictures, by slot.
    fn stored(&self) -> impl Iterator<Item = (usize, &Store)> {
        self.stores
            .iter()
            .enumerate()
            .filter_map(|(i, s)| Some((i, s.as_ref()?)))
    }

    /// Every stored picture used for reference.
    fn references(&self) -> Vec<Reference> {
        self.stored()
            .filter_map(|(slot, s)| {
                Some(Reference {
                    slot: slot_number(slot),
                    poc: s.poc,
                    long_term: s.marking? == Marking::LongTerm,
                    generated: s.generated,
                })
            })
            .collect()
    }

    /// The first empty slot below the sequence's slot count.
    fn free_slot(&self) -> Option<usize> {
        let slots = self.active.map_or(MOST_SLOTS, |p| p.slots);
        self.stores.iter().take(slots).position(Option::is_none)
    }
}

/// A slot index as the public types give it: slots are below [`MOST_SLOTS`].
fn slot_number(slot: usize) -> u8 {
    u8::try_from(slot).unwrap_or(u8::MAX)
}

#[cfg(test)]
mod tests;
