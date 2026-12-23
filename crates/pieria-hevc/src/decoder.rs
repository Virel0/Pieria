//! [`Decoder`]: an HEVC stream taken a NAL unit at a time, decoded picture by picture, and the
//! pictures handed on in output order through the decoded picture buffer of `pieria-headers`.

use std::sync::Arc;

use pieria_core::Limits;
use pieria_headers::hevc::{
    Dpb, MOST_SLOTS, NalHeader, Output, Pps, Sps, nal_header, parse_picture, parse_sequence,
    parse_slice_header, picture_ids, slice_pps_id,
};

use crate::error::DecodeError;
use crate::layout::Layout;
use crate::output::{Frame, Stats, write};
use crate::picture::{Current, Picture, Pool};
use crate::scratch::Scratch;
use crate::tools::Tools;
use crate::transform::Factors;

mod checks;
mod picture;

use picture::Pending;

/// The largest parameter set IDs, plus one.
const SPS_IDS: usize = 16;
const PPS_IDS: usize = 64;

/// Where a decoded picture goes: a sink taking each frame in output order.
pub type Sink<'s> = dyn FnMut(&Frame<'_>) -> std::io::Result<()> + 's;

/// A parameter set as the stream last sent it: its NAL unit, to tell a repeat from a change,
/// and what it says.
#[derive(Debug, Clone)]
struct Kept<T> {
    nal: Vec<u8>,
    set: Arc<T>,
}

/// What a picture is decoded under, worked out once for the pictures that share it.
#[derive(Debug, Clone)]
struct Shared {
    sps: Arc<Sps>,
    pps: Arc<Pps>,
    layout: Arc<Layout>,
    factors: Option<Arc<Factors>>,
}

/// An HEVC stream being decoded on the processor. Give it each NAL unit in order, whole with
/// its two-byte header and without its start code, with [`Decoder::push`], then call
/// [`Decoder::finish`]; decoded pictures go to the sink given, in output order.
///
/// It decodes the Main and Main 10 profiles: 4:2:0 at 8 or 10 bits. Other chroma formats and
/// bit depths, the range extensions' tools, and tiles together with wavefronts are refused as
/// unsupported (`Error::Unsupported`) as the first picture needing them begins. A stream may start
/// anywhere: slice segments before the parameter sets they name are skipped, as are the
/// pictures H.265 leaves out where decoding starts, and a reference picture that isn't there
/// is stood for by a grey one, which is counted. Only the base layer is decoded.
///
/// Once the sink fails, the decoder is finished: every later `push` and `finish` gives the
/// sink's error again and does nothing.
#[derive(Debug)]
pub struct Decoder {
    limits: Limits,
    sequences: Vec<Option<Kept<Sps>>>,
    pictures: Vec<Option<Kept<Pps>>>,
    dpb: Dpb,
    current: Option<Pending>,
    /// Whether the picture whose segments come is being left out: they are passed over
    /// without being counted.
    leaving_out: bool,
    /// The picture in each slot, and whether it was decoded rather than made up for a
    /// reference that isn't there: only decoded pictures are put out.
    stores: Vec<Option<Arc<Picture>>>,
    decoded: [bool; MOST_SLOTS],
    /// Where each slot's picture is cropped.
    crops: [[usize; 4]; MOST_SLOTS],
    /// The tag given for the units pushed now, and each slot's picture's.
    tag: Option<u64>,
    tags: [Option<u64>; MOST_SLOTS],
    /// What the last picture was decoded under, for the next if it names the same sets.
    shared: Option<Shared>,
    /// The last picture decoded, which lost blocks are concealed from.
    last: Option<Arc<Picture>>,
    /// A mid-grey picture that missing references stand for.
    grey: Option<Arc<Picture>>,
    scratch: Scratch,
    /// What the last picture was decoded in, for the next.
    room: Current,
    /// Buffers of finished pictures no longer needed.
    pool: Pool,
    tools: Tools,
    /// The sink's error, once it failed: the decoder is finished.
    failed: Option<std::io::ErrorKind>,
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
            current: None,
            leaving_out: false,
            stores: vec![None; MOST_SLOTS],
            decoded: [false; MOST_SLOTS],
            crops: [[0; 4]; MOST_SLOTS],
            tag: None,
            tags: [None; MOST_SLOTS],
            shared: None,
            last: None,
            grey: None,
            scratch: Scratch::default(),
            room: Current::default(),
            pool: Pool::default(),
            tools: Tools::default(),
            failed: None,
            out: Vec::new(),
            stats: Stats::default(),
        }
    }

    /// Tags the units pushed from now on with `tag`, such as the place of the frame of a file
    /// they came from: the pictures whose first slice segment they hold carry it when handed
    /// on.
    pub fn set_tag(&mut self, tag: Option<u64>) {
        self.tag = tag;
    }

    /// What the stream held besides its pictures, so far.
    pub fn stats(&self) -> Stats {
        self.stats
    }

    /// How often the stream so far used `tool`, in debug builds, which count them.
    #[cfg(debug_assertions)]
    #[doc(hidden)]
    pub fn tool_count(&self, tool: crate::Tool) -> u64 {
        self.tools.count(tool)
    }

    /// Takes the next NAL unit, whole with its two-byte header, handing pictures to `sink` as
    /// they are ready, in output order. Refuses a stream the decoder doesn't decode, and stops
    /// when the sink fails.
    pub fn push(&mut self, nal: &[u8], sink: &mut Sink<'_>) -> Result<(), DecodeError> {
        if let Some(kind) = self.failed {
            return Err(DecodeError::Write(kind));
        }
        let Ok(header) = nal_header(nal) else {
            return Ok(());
        };
        if header.nuh_layer_id != 0 {
            return Ok(());
        }
        match header.nal_unit_type {
            NalHeader::SPS => self.sequence(nal),
            NalHeader::PPS => self.picture_set(nal),
            NalHeader::EOS | NalHeader::EOB => {
                self.end_picture(sink)?;
                self.dpb.end_of_sequence();
            }
            _ if header.is_slice() => return self.segment(nal, sink),
            _ => {}
        }
        Ok(())
    }

    /// Ends the stream: decodes the last picture and hands on every picture still waiting.
    pub fn finish(&mut self, sink: &mut Sink<'_>) -> Result<(), DecodeError> {
        if let Some(kind) = self.failed {
            return Err(DecodeError::Write(kind));
        }
        self.end_picture(sink)?;
        let flushed = self.dpb.flush();
        self.output(&flushed, sink)?;
        self.stores.iter_mut().for_each(|s| *s = None);
        self.decoded = [false; MOST_SLOTS];
        self.last = None;
        Ok(())
    }

    /// Keeps a sequence parameter set; a changed one replaces the old, and the picture
    /// parameter sets read under the old one are read again under it.
    fn sequence(&mut self, nal: &[u8]) {
        let Ok(sps) = parse_sequence(nal, &self.limits) else {
            return;
        };
        let id = sps.sps_seq_parameter_set_id;
        let Some(entry) = self.sequences.get_mut(usize::from(id)) else {
            return;
        };
        if entry.as_ref().is_some_and(|k| k.nal == nal) {
            return;
        }
        let sps = Arc::new(sps);
        *entry = Some(Kept {
            nal: nal.to_vec(),
            set: Arc::clone(&sps),
        });
        for kept in &mut self.pictures {
            let Some(k) = kept
                .as_ref()
                .filter(|k| k.set.pps_seq_parameter_set_id == id)
            else {
                continue;
            };
            *kept = parse_picture(&k.nal, &sps).ok().map(|pps| Kept {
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
        let Ok(pps) = parse_picture(nal, &sps.set) else {
            return;
        };
        if let Some(entry) = self.pictures.get_mut(usize::from(id))
            && entry.as_ref().is_none_or(|k| k.nal != nal)
        {
            *entry = Some(Kept {
                nal: nal.to_vec(),
                set: Arc::new(pps),
            });
        }
    }

    /// The parameter sets a slice segment names, if the stream sent them.
    fn sets_for(&self, nal: &[u8]) -> Option<(Arc<Sps>, Arc<Pps>)> {
        let pps_id = slice_pps_id(nal).ok()?;
        let pps = self.pictures.get(usize::from(pps_id))?.as_ref()?;
        let sps_id = pps.set.pps_seq_parameter_set_id;
        let sps = self.sequences.get(usize::from(sps_id))?.as_ref()?;
        Some((Arc::clone(&sps.set), Arc::clone(&pps.set)))
    }

    /// Takes a slice segment: begins its picture if it is the picture's first, then decodes
    /// it into the picture.
    fn segment(&mut self, nal: &[u8], sink: &mut Sink<'_>) -> Result<(), DecodeError> {
        // first_slice_segment_in_pic_flag, the payload's first bit.
        let first = nal.get(2).is_some_and(|b| b & 0x80 != 0);
        if first {
            self.end_picture(sink)?;
            let Some((sps, pps)) = self.sets_for(nal) else {
                self.stats.skipped_slices += 1;
                return Ok(());
            };
            let Ok(header) = parse_slice_header(nal, &sps, &pps, None, &self.limits) else {
                self.stats.skipped_slices += 1;
                return Ok(());
            };
            self.begin_picture(sps, pps, &header, sink)?;
            self.decode_segment(nal, header);
            return Ok(());
        }
        let Some(current) = self.current.as_mut() else {
            if !self.leaving_out {
                self.stats.skipped_slices += 1;
            }
            return Ok(());
        };
        // A dependent segment continues the segment before it, so once one is lost the
        // dependent ones after it are too, until an independent segment comes.
        let independent = current.independent.as_ref();
        let (sps, pps) = (&current.shared.sps, &current.shared.pps);
        let Ok(header) = parse_slice_header(nal, sps, pps, independent, &self.limits) else {
            current.independent = None;
            self.stats.skipped_slices += 1;
            return Ok(());
        };
        self.decode_segment(nal, header);
        Ok(())
    }

    /// Hands on the pictures `out` names, but any whose slot holds no decoded picture.
    fn output(&mut self, out: &[Output], sink: &mut Sink<'_>) -> Result<(), DecodeError> {
        for o in out {
            let slot = usize::from(o.slot);
            if self.decoded.get(slot) != Some(&true) {
                continue;
            }
            let (Some(Some(picture)), Some(&crop)) = (self.stores.get(slot), self.crops.get(slot))
            else {
                continue;
            };
            write(picture, crop, &mut self.out);
            let frame = Frame {
                size: [crop[2] as u32, crop[3] as u32],
                bit_depth: picture.bit_depth as u8,
                data: &self.out,
                order: o.poc,
                tag: self.tags.get(slot).copied().flatten(),
            };
            if let Err(e) = sink(&frame) {
                self.failed = Some(e.kind());
                return Err(DecodeError::Write(e.kind()));
            }
            self.stats.frames += 1;
        }
        Ok(())
    }
}
