//! What a sequence keeps between its frames coded this way, and how the encoder codes one.

use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex};

use pieria_core::Error;

use super::{Lean, Window};
use crate::cdf::Cdfs;
use crate::coarse::Coarse;
use crate::crew::Crew;
use crate::encoder::flow::INVALID;
use crate::encoder::flow::turns::{Share, Turns};
use crate::encoder::tiled::Coding;
use crate::encoder::{Encoded, Encoder, Picture};
use crate::lean::cell::{Back, Moves, Work};
use crate::lean::field::Field;
use crate::lean::{Frame, Rows, Sample, source};
use crate::obu::{self, kind};
use crate::order::Order;
use crate::plane::Plane;
use crate::planes_in::{Given, Planes};
use crate::quant::chroma_delta;

/// A frame kept to predict from: its reconstruction, its borders filled, and the small
/// copies of its luma plane.
#[derive(Debug, Default, Clone)]
pub(crate) struct Stored<T> {
    frame: Frame<T>,
    coarse: Coarse,
    /// How its blocks moved.
    field: Field,
}

/// The frames a sequence predicts from, in planes of their samples' own size, and the
/// buffers its frames are coded in. A copy shares both.
#[derive(Debug, Default, Clone)]
pub(crate) struct Kept<T> {
    /// The frames, each at its place.
    frames: Vec<Arc<Stored<T>>>,
    /// The place of the frame before, where each frame predicts from the one before.
    at: usize,
    room: Arc<Room<T>>,
}

/// The buffers frames are coded in, shared by those coded beside each other.
#[derive(Debug, Default)]
pub(crate) struct Room<T> {
    /// Frames no one reads any more, to be written again.
    spare: Mutex<Vec<Stored<T>>>,
    /// The threads, which stay from one frame to the next.
    crew: Crew,
    /// Which of the frames' threads work.
    turns: Turns,
    /// The picture's superblocks and the threads' buffers, between frames.
    squares: Mutex<Vec<source::Square<T>>>,
    works: Mutex<Vec<Work<T>>>,
    /// The filters' windows.
    windows: Mutex<Vec<Window<T>>>,
}

/// Where an inter frame's references lie among the frames kept, and where it goes.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Places {
    /// The frame shown before it.
    pub(crate) last: usize,
    /// The frame shown after it, if it predicts from one too.
    pub(crate) back: Option<usize>,
    /// Where its reconstruction goes.
    pub(crate) into: usize,
    /// Whether a later frame predicts from it.
    pub(crate) referred: bool,
    /// What its header says of its place among the others, in a stream with order hints.
    pub(crate) order: Option<Order>,
    /// How many pictures before it the first is shown, and how many after it the second.
    pub(crate) spans: (u8, u8),
    /// How many threads code it.
    pub(crate) threads: usize,
    /// For a frame that codes on the threads others leave idle: how many may be at work.
    pub(crate) under: Option<usize>,
}

/// What one inter frame reads: the frames it predicts from, and the buffers it is coded in.
#[derive(Debug, Clone)]
pub(crate) struct Shown<T> {
    last: Arc<Stored<T>>,
    back: Option<Arc<Stored<T>>>,
    room: Arc<Room<T>>,
}

impl<T: Sample> Shown<T> {
    /// A frame to write, whose samples may be anything.
    pub(crate) fn blank(&self) -> Stored<T> {
        self.room.blank()
    }

    /// Lets the frames go, and `written`, which no frame predicts from, for a later one.
    pub(crate) fn finish(self, written: Stored<T>) {
        if let Ok(mut spare) = self.room.spare.lock() {
            spare.push(written);
        }
    }
}

impl<T: Sample> Room<T> {
    /// A frame to write, whose samples may be anything.
    fn blank(&self) -> Stored<T> {
        let spare = self.spare.lock().ok().and_then(|mut spare| spare.pop());
        spare.unwrap_or_default()
    }
}

impl<T: Sample> Kept<T> {
    /// The threads its frames are coded on.
    pub(crate) fn crew(&self) -> &Crew {
        &self.room.crew
    }

    /// What a frame reads that predicts from those `places` names; none if one isn't kept.
    pub(crate) fn shown(&self, places: &Places) -> Option<Shown<T>> {
        let at = |place: usize| self.frames.get(place).cloned();
        Some(Shown {
            last: at(places.last)?,
            back: match places.back {
                Some(place) => Some(at(place)?),
                None => None,
            },
            room: Arc::clone(&self.room),
        })
    }

    /// Puts `stored` at `place`; what was there is written again later, if no frame still
    /// reads it.
    pub(crate) fn put(&mut self, place: usize, stored: Stored<T>) {
        if self.frames.len() <= place {
            self.frames.resize_with(place + 1, Arc::default);
        }
        if let Some(slot) = self.frames.get_mut(place) {
            let old = std::mem::replace(slot, Arc::new(stored));
            if let (Some(old), Ok(mut spare)) = (Arc::into_inner(old), self.room.spare.lock()) {
                spare.push(old);
            }
        }
    }

    /// Takes `planes`, the reconstruction of a frame of which `shown` columns and rows
    /// show, coded some other way, as the frame to predict from, at place 0.
    pub(crate) fn refer(&mut self, planes: &[Plane; 3], shown: (usize, usize)) {
        let [luma, ..] = planes;
        let (width, rows) = (luma.width(), luma.rows());
        self.at = 0;
        let mut stored = self.room.blank();
        if !stored.frame.is(width, rows) {
            stored.frame = Frame::new(width, rows);
        }
        for (k, bands) in stored.frame.rows_mut().iter_mut().enumerate() {
            for (plane, (band, from)) in bands.iter_mut().zip(planes).enumerate() {
                let sub = plane.min(1);
                for y in (k * 64) >> sub..((k + 1) * 64) >> sub {
                    let line = from.row(0, y, width >> sub);
                    let into = band.rest_mut(0, y as i64);
                    for (d, &s) in into.iter_mut().zip(line) {
                        *d = T::of(s);
                    }
                }
            }
        }
        let [luma, ..] = &stored.frame.planes;
        stored.coarse = Coarse::of_lean(luma);
        stored.field.clear(0, 0);
        for bands in &mut stored.frame.rows_mut() {
            for (plane, band) in bands.iter_mut().enumerate() {
                let sub = plane.min(1);
                band.extend(shown.0.div_ceil(1 << sub), shown.1.div_ceil(1 << sub));
            }
        }
        self.put(0, stored);
    }
}

impl<T: Sample> Stored<T> {
    /// The `w` × `h` samples that show of `plane`, by rows.
    fn crop(&self, plane: usize, (w, h): (usize, usize)) -> Vec<u16> {
        let mut out = Vec::with_capacity(w * h);
        if let Some(p) = self.frame.planes.get(plane) {
            for y in 0..h {
                let row = p.from(0, y as i64).iter().take(w);
                out.extend(row.map(|&s| Into::<u16>::into(s)));
            }
        }
        out
    }
}

/// What a frame predicts from isn't there.
pub(crate) const MISSING: Error = Error::Invalid {
    at: 0,
    what: "AV1 encoder reference planes",
};

/// A frame coded this way: its OBUs, the CDFs it saves, its quantizer, and the sum of
/// absolute differences its superblocks' searches were left with.
pub(crate) type Placed = (Vec<u8>, Cdfs, u8, u64);

impl Encoder {
    /// Whether the encoder codes inter frames in planes of the samples' own size
    /// ([`Encoder::encode_lean`]): with [`crate::Preset::LIVE`] and without loop
    /// restoration.
    pub(crate) fn lean(&self) -> bool {
        self.preset.effort().live && !self.tools.restoration && self.forward.quicker().is_some()
    }

    /// Encodes `picture` as an inter frame predicting from the frame `kept` holds, which
    /// then holds this one, starting from `cdfs` if they carry, at `quantizer` or coarser
    /// ones until it fits; with the CDFs the frame saves.
    pub(crate) fn encode_lean<T: Sample>(
        &self,
        picture: &Picture<'_>,
        kept: &mut Kept<T>,
        cdfs: Option<&Cdfs>,
        quantizer: u8,
    ) -> Result<(Encoded, Cdfs, u64), Error> {
        let places = Places {
            last: kept.at,
            back: None,
            into: kept.at ^ 1,
            referred: true,
            order: None,
            spans: (1, 0),
            threads: self.threads.get(),
            under: None,
        };
        let shown = kept.shown(&places).ok_or(MISSING)?;
        let mut room = shown.blank();
        let mut planes = Planes::new(T::DEPTH);
        planes.fill([picture.y, picture.u, picture.v])?;
        let planes = Given::Own(planes);
        let planes = T::planes(&planes, self.sizes()).ok_or(INVALID)?;
        let coded = self.encode_placed(planes, (&shown, &mut room), cdfs, quantizer, &places);
        let reconstruction = self.cropped(&room);
        drop(shown);
        kept.put(places.into, room);
        let (obus, saved, qindex, sad) = coded?;
        kept.at = places.into;
        let sequence_header = self.header();
        let mut data = Vec::with_capacity(obus.len() + sequence_header.len() + 8);
        obu::obu(kind::TEMPORAL_DELIMITER, &[], &mut data);
        obu::obu(kind::SEQUENCE_HEADER, &sequence_header, &mut data);
        data.extend_from_slice(&obus);
        let encoded = Encoded {
            data,
            reconstruction,
            quantizer: qindex,
        };
        Ok((encoded, saved, sad))
    }

    /// The reconstruction `stored` holds as [`Encoded`] gives it: empty unless the encoder
    /// was asked for it.
    pub(crate) fn cropped<T: Sample>(&self, stored: &Stored<T>) -> [Vec<u16>; 3] {
        let frame = self.bare_frame(1);
        std::array::from_fn(|plane| match self.reconstruction {
            true => stored.crop(plane, frame.visible(plane)),
            false => Vec::new(),
        })
    }

    /// Encodes `picture` as an inter frame predicting from the frames of `shown`,
    /// which `places` names, into `room`, starting from `cdfs` if they carry, at `quantizer`
    /// or coarser ones until it fits.
    pub(crate) fn encode_placed<T: Sample>(
        &self,
        picture: [Rows<'_, T>; 3],
        (shown, room): (&Shown<T>, &mut Stored<T>),
        cdfs: Option<&Cdfs>,
        quantizer: u8,
        places: &Places,
    ) -> Result<Placed, Error> {
        let cdfs = cdfs.filter(|_| self.layout.carry);
        let mut qindex = quantizer.max(1);
        loop {
            let at = (qindex, true);
            if let Some(coded) = self.lean_attempt(picture, (shown, room), cdfs, at, places)? {
                return Ok(coded);
            }
            if qindex == u8::MAX {
                break;
            }
            qindex = qindex.saturating_add((qindex / 2).max(32));
        }
        self.lean_attempt(picture, (shown, room), cdfs, (u8::MAX, false), places)?
            .ok_or(Error::Invalid {
                at: 0,
                what: "AV1 encoder: a frame without coefficients past its byte bound",
            })
    }

    /// [`Encoder::encode_placed`] at `qindex`, with coefficients if `coefficients`; none if
    /// the frame's OBUs would be more than its bound.
    fn lean_attempt<T: Sample>(
        &self,
        picture: [Rows<'_, T>; 3],
        (shown, room): (&Shown<T>, &mut Stored<T>),
        saved: Option<&Cdfs>,
        (qindex, coefficients): (u8, bool),
        places: &Places,
    ) -> Result<Option<Placed>, Error> {
        let cdfs = match saved {
            Some(saved) => saved.loaded(),
            None => Cdfs::new(qindex),
        };
        let source = self.source_of(picture)?;
        let frame = self.bare_frame(qindex);
        let mut filters = self.known_filters(&frame);
        filters.order = places.order;
        let (width, rows) = frame.padded();
        if !room.frame.is(width, rows) {
            room.frame = Frame::new(width, rows);
        }
        room.coarse = std::mem::take(&mut room.coarse).sized(width, rows);
        let (last, back, kept) = (&shown.last, shown.back.as_deref(), &shown.room);
        let lean = Lean {
            frame: &frame,
            picture: source,
            source: source::Source::new(
                source.planes,
                source.sizes,
                (rows / 64, width / 64),
                &kept.squares,
            ),
            reference: &last.frame,
            coarse: &last.coarse,
            back: back.map(|stored| Back {
                reference: &stored.frame,
                coarse: &stored.coarse,
            }),
            bare: !places.referred && !self.reconstruction,
            moves: Moves {
                // Frames coded each from the one before start as they always did.
                fields: match places.order {
                    Some(_) => [back.map(|stored| &stored.field), Some(&last.field)],
                    None => [None, None],
                },
                spans: places.spans,
            },
            leaf: !places.referred,
            sad: AtomicU64::new(0),
            forward: &self.forward,
            coefficients,
            effort: self.preset.effort(),
            coding: Coding {
                frame: &frame,
                layout: &self.layout,
                filters: &filters,
                cdfs: &cdfs,
                bound: self.bound(),
                chroma_delta: chroma_delta(frame.qindex, true),
                inter: true,
                carried: saved.is_some(),
                threads: places.threads.max(1),
            },
            share: places.order.map(|_| Share {
                turns: &kept.turns,
                under: places.under,
            }),
            crew: &kept.crew,
            works: &kept.works,
            windows: &kept.windows,
        };
        let written = lean.run(&mut room.frame, &mut room.coarse, &mut room.field);
        let Lean {
            source,
            coding,
            sad,
            ..
        } = lean;
        source.finish();
        let assembled = written.and_then(|w| Ok(coding.assemble(w.ok_or(Error::Thread)?)));
        let Some((obus, saved)) = assembled? else {
            return Ok(None);
        };
        Ok(Some((obus, saved, qindex, sad.into_inner())))
    }
}
