//! [`Decoder`]: an AV1 stream taken a temporal unit at a time, its frames decoded and the
//! frames it shows handed on, with the reference slots of `pieria-headers`.

use std::sync::Arc;

use pieria_core::{Error, Limits};
use pieria_headers::av1::{self as headers, MOST_SLOTS, Stream, kind, obus_within};

use crate::cdf::Cdfs;
use crate::error::{DecodeError, unsupported};
use crate::motion_field::SavedMotion;
use crate::output::{Frame, Stats, write};
use crate::picture::{Image, of_either};
use crate::tools::{Tool, Tools};

mod filters;
mod frame;

#[cfg(test)]
pub(crate) use frame::{End, frame_ctx};
pub(crate) use frame::{FromUnit, TileSource};

/// `MC_IDENTITY`, the `matrix_coefficients` of a stream that holds RGB.
const MC_IDENTITY: u8 = 0;

/// Where a decoded frame goes: a sink taking each frame in output order.
pub type Sink<'s> = dyn FnMut(&Frame<'_>) -> std::io::Result<()> + 's;

/// What is kept of a decoded frame while a reference slot holds it.
#[derive(Debug)]
pub(crate) struct Stored {
    pub(crate) picture: Image,
    /// The CDFs the frame ended with, for a frame that names it its primary reference.
    pub(crate) cdfs: Cdfs,
    /// `RefUpscaledWidth` and `RefFrameHeight`.
    pub(crate) size: [usize; 2],
    /// `RefMiRows` and `RefMiCols`.
    pub(crate) mi_rows: usize,
    pub(crate) mi_cols: usize,
    /// Whether it is a key frame or an intra-only frame.
    pub(crate) intra: bool,
    /// `SavedOrderHints`: the order hint of each of its reference frames.
    pub(crate) order_hints: [u8; 8],
    /// `SavedRefFrames` and `SavedMvs`, of each 8x8 block.
    pub(crate) motion: SavedMotion,
    /// `SavedSegmentIds`, a row of `mi_cols` after another.
    pub(crate) segment_ids: Vec<u8>,
}

/// An AV1 stream being decoded on the processor. Give it each temporal unit in order, in the
/// low overhead bitstream format (as MP4 and Matroska hold their samples), with
/// [`Decoder::push`], then call [`Decoder::finish`]; the frames the stream shows go to the
/// sink given, in output order.
///
/// It decodes the Main profile: 4:2:0 and monochrome at 8 or 10 bits. The High and
/// Professional profiles and large scale tile decoding are refused as unsupported
/// (`Error::Unsupported`) as the first frame needing them comes. A stream may start anywhere:
/// frames before the first key frame are passed over, and a temporal unit that can't be read
/// is dropped whole and counted.
///
/// Once the sink fails, the decoder is finished: every later `push` and `finish` gives the
/// sink's error again and does nothing.
pub struct Decoder {
    limits: Limits,
    stream: Stream,
    /// The frame in each slot of the picture buffer.
    slots: [Option<Arc<Stored>>; MOST_SLOTS],
    /// The frame decoded last, which a damaged tile is concealed from.
    last: Option<Arc<Stored>>,
    /// `Quantizer_Matrix`, derived when the first frame using quantizer matrices comes.
    qmatrix: Option<Arc<Vec<u8>>>,
    /// The tag given for the units pushed now.
    tag: Option<u64>,
    shown: i32,
    /// Whether film grain is added to the frames handed on.
    film_grain: bool,
    tools: Tools,
    /// The sink's error, once it failed: the decoder is finished.
    failed: Option<std::io::ErrorKind>,
    out: Vec<u8>,
    stats: Stats,
    /// Why the last unit dropped was unreadable, for the tests' crafted streams.
    #[cfg(test)]
    pub(crate) last_dropped: Option<String>,
}

impl std::fmt::Debug for Decoder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Decoder")
            .field("stats", &self.stats)
            .finish_non_exhaustive()
    }
}

impl Decoder {
    /// A decoder at the start of a stream; `limits` bound each frame's allocations.
    pub fn new(limits: &Limits) -> Self {
        let mut stream = Stream::new();
        // SVT-AV1 writes them, and each frame's memory is its own here.
        stream.larger_frames = true;
        Self {
            limits: *limits,
            stream,
            slots: Default::default(),
            last: None,
            qmatrix: None,
            tag: None,
            shown: 0,
            film_grain: true,
            tools: Tools::default(),
            failed: None,
            out: Vec::new(),
            stats: Stats::default(),
            #[cfg(test)]
            last_dropped: None,
        }
    }

    /// Tags the units pushed from now on with `tag`, such as the place of the frame of a file
    /// they came from: the frame a unit shows carries it when handed on.
    pub fn set_tag(&mut self, tag: Option<u64>) {
        self.tag = tag;
    }

    /// Chooses the operating point to decode (`choose_operating_point( )`), 0 by default;
    /// call it before the first unit.
    pub fn set_operating_point(&mut self, point: usize) {
        self.stream.operating_point = point;
    }

    /// Chooses whether the film grain a stream describes is added to the frames handed on,
    /// as the stream means them to be seen; it is by default. Without it the frames are the
    /// ones the stream predicts from.
    pub fn set_film_grain(&mut self, apply: bool) {
        self.film_grain = apply;
    }

    /// What the stream held besides its frames, so far.
    pub fn stats(&self) -> Stats {
        Stats {
            skipped_pictures: self.stream.skipped_frames(),
            ..self.stats
        }
    }

    /// How often the stream so far used `tool`, in debug builds, which count them.
    #[cfg(debug_assertions)]
    #[doc(hidden)]
    pub fn tool_count(&self, tool: crate::Tool) -> u64 {
        self.tools.count(tool)
    }

    /// `RefOrderHint`, for a test's writer of frame headers.
    #[cfg(test)]
    pub(crate) fn ref_order_hints(&self) -> [u8; 8] {
        let slots = &self.stream.refs().slots;
        std::array::from_fn(|i| slots[i].order_hint)
    }

    /// Takes the next temporal unit, handing the frame it shows to `sink`. Refuses a stream
    /// the decoder doesn't decode, and stops when the sink fails.
    ///
    /// After a refusal (`Error::Unsupported` or `Error::TooLarge`) the stream is over for
    /// this decoder: the unit's headers have been taken but its frame was not decoded, so
    /// later units would predict from frames that aren't there. Start again with a new
    /// decoder, at a key frame, if the rest is wanted.
    pub fn push(&mut self, unit: &[u8], sink: &mut Sink<'_>) -> Result<(), DecodeError> {
        self.push_from(unit, &mut FromUnit(unit), sink)
    }

    /// [`Decoder::push`], with the tiles' symbols taken from `source`.
    pub(crate) fn push_from<T: TileSource>(
        &mut self,
        unit: &[u8],
        source: &mut T,
        sink: &mut Sink<'_>,
    ) -> Result<(), DecodeError> {
        if let Some(kind) = self.failed {
            return Err(DecodeError::Write(kind));
        }
        let frames = match self.read_unit(unit) {
            Ok(frames) => frames,
            Err(e @ (Error::Unsupported { .. } | Error::TooLarge { .. })) => return Err(e.into()),
            Err(e) => {
                #[cfg(test)]
                {
                    self.last_dropped = Some(e.to_string());
                }
                let _ = e;
                self.stats.dropped_units += 1;
                return Ok(());
            }
        };
        for frame in &frames {
            if let Some(decode) = &frame.decode {
                let stored = self.decode_frame(source, frame, decode)?;
                let stored = Arc::new(stored);
                self.last = Some(Arc::clone(&stored));
                if let Some(slot) = self.slots.get_mut(usize::from(decode.slot)) {
                    *slot = Some(stored);
                }
                self.stats.pictures += 1;
            }
            if let Some(shown) = &frame.shown {
                self.show(shown, sink)?;
            }
        }
        Ok(())
    }

    /// Ends the stream. Every frame shown has been handed on already: AV1 shows each frame
    /// in the unit that completes it.
    pub fn finish(&mut self, _sink: &mut Sink<'_>) -> Result<(), DecodeError> {
        if let Some(kind) = self.failed {
            return Err(DecodeError::Write(kind));
        }
        self.slots = Default::default();
        self.last = None;
        Ok(())
    }

    /// The frames of a temporal unit, as the stream's headers describe them.
    fn read_unit(&mut self, unit: &[u8]) -> Result<Vec<headers::Frame>, Error> {
        let obus = obus_within(unit, &self.limits)?;
        if obus.iter().any(|o| o.obu_type == kind::TILE_LIST) {
            return Err(Error::Unsupported {
                at: 0,
                what: "AV1 large scale tile decoding",
            });
        }
        let frames = self.stream.obus(&obus, &self.limits)?;
        if self
            .stream
            .sequence()
            .is_some_and(|seq| seq.seq_profile != 0)
        {
            return Err(Error::Unsupported {
                at: 0,
                what: "an AV1 profile other than Main",
            });
        }
        Ok(frames)
    }

    /// Hands on the frame `shown` names.
    fn show(&mut self, shown: &headers::Shown, sink: &mut Sink<'_>) -> Result<(), DecodeError> {
        let Some(Some(stored)) = self.slots.get(usize::from(shown.slot)) else {
            self.stats.missing_references += 1;
            return Ok(());
        };
        let grain = &shown.film_grain;
        let mut grained = None;
        if self.film_grain && grain.apply_grain {
            let identity = self
                .stream
                .sequence()
                .is_some_and(|seq| seq.color_config.matrix_coefficients == MC_IDENTITY);
            let mut copy = stored.picture.clone_within(&self.limits)?;
            of_either!(&mut copy, p => crate::grain::apply(grain, p, identity, &self.limits))?;
            // Counted where the grain changes samples: some plane has scaling points.
            let luma = grain.num_y_points > 0;
            let any = luma || grain.num_cb_points > 0 || grain.num_cr_points > 0;
            self.tools.hit_if(any, Tool::FilmGrain);
            self.tools
                .hit_if(any && grain.overlap_flag, Tool::FilmGrainOverlap);
            let from_luma = luma && grain.chroma_scaling_from_luma;
            self.tools.hit_if(from_luma, Tool::FilmGrainChromaFromLuma);
            self.tools
                .hit_if(any && !grain.update_grain, Tool::FilmGrainFromReference);
            grained = Some(copy);
        }
        let picture = grained.as_ref().unwrap_or(&stored.picture);
        let size = of_either!(picture, p => {
            write(p, &mut self.out);
            [p.width as u32, p.height as u32]
        });
        let (bit_depth, monochrome) = picture.format();
        let frame = Frame {
            size,
            render_size: [shown.render_size.0, shown.render_size.1],
            bit_depth: bit_depth as u8,
            monochrome,
            data: &self.out,
            order: self.shown,
            tag: self.tag,
        };
        if let Err(e) = sink(&frame) {
            self.failed = Some(e.kind());
            return Err(DecodeError::Write(e.kind()));
        }
        self.shown = self.shown.wrapping_add(1);
        self.stats.frames += 1;
        Ok(())
    }
}

/// Refuses what this decoder doesn't do yet.
fn check(what: bool, name: &'static str) -> Result<(), DecodeError> {
    if what { Err(unsupported(name)) } else { Ok(()) }
}
