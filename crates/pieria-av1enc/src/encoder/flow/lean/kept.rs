//! What a sequence keeps between its frames coded this way, and how the encoder codes one.

use std::sync::Mutex;
use std::sync::atomic::AtomicU64;

use pieria_core::Error;

use super::{Lean, Window};
use crate::cdf::Cdfs;
use crate::coarse::Coarse;
use crate::encoder::tiled::Coding;
use crate::encoder::{Encoded, Encoder, Picture};
use crate::lean::cell::{Back, Moves, Work};
use crate::lean::field::Field;
use crate::lean::{Frame, Sample, source};
use crate::obu::{self, kind};
use crate::order::Order;
use crate::plane::Plane;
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
/// buffers its frames are coded in.
#[derive(Debug, Default)]
pub(crate) struct Kept<T> {
    /// The frames, each at its place; the last is the one being coded.
    frames: Vec<Stored<T>>,
    /// The place of the frame before, where each frame predicts from the one before.
    at: usize,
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
}

impl<T: Sample> Clone for Kept<T> {
    /// The frames to predict from, without the buffers.
    fn clone(&self) -> Self {
        Self {
            frames: self.frames.clone(),
            at: self.at,
            ..Self::default()
        }
    }
}

impl<T: Sample> Kept<T> {
    /// Takes out the frame at `place`, an empty one if there is none yet.
    pub(crate) fn take(&mut self, place: usize) -> Stored<T> {
        if self.frames.len() <= place {
            self.frames.resize_with(place + 1, Stored::default);
        }
        let stored = self.frames.get_mut(place);
        stored.map(std::mem::take).unwrap_or_default()
    }

    /// Puts `stored` at `place`, which [`Kept::take`] made.
    pub(crate) fn put(&mut self, place: usize, stored: Stored<T>) {
        if let Some(slot) = self.frames.get_mut(place) {
            *slot = stored;
        }
    }

    /// Takes `planes`, the reconstruction of a frame of which `shown` columns and rows
    /// show, coded some other way, as the frame to predict from, at place 0.
    pub(crate) fn refer(&mut self, planes: &[Plane; 3], shown: (usize, usize)) {
        let [luma, ..] = planes;
        let (width, rows) = (luma.width(), luma.rows());
        self.at = 0;
        let mut stored = self.take(0);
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
        };
        let mut room = kept.take(places.into);
        let coded = self.encode_placed(picture, (kept, &mut room), cdfs, quantizer, &places);
        let reconstruction = self.cropped(&room);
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

    /// Encodes `picture` as an inter frame predicting from the frames of `kept` that
    /// `places` names, into `room`, taken out of the place it names, starting from `cdfs` if they carry, at
    /// `quantizer` or coarser ones until it fits.
    pub(crate) fn encode_placed<T: Sample>(
        &self,
        picture: &Picture<'_>,
        (kept, room): (&Kept<T>, &mut Stored<T>),
        cdfs: Option<&Cdfs>,
        quantizer: u8,
        places: &Places,
    ) -> Result<Placed, Error> {
        let cdfs = cdfs.filter(|_| self.layout.carry);
        let mut qindex = quantizer.max(1);
        loop {
            let at = (qindex, true);
            if let Some(coded) = self.lean_attempt(picture, (kept, room), cdfs, at, places)? {
                return Ok(coded);
            }
            if qindex == u8::MAX {
                break;
            }
            qindex = qindex.saturating_add((qindex / 2).max(32));
        }
        self.lean_attempt(picture, (kept, room), cdfs, (u8::MAX, false), places)?
            .ok_or(Error::Invalid {
                at: 0,
                what: "AV1 encoder: a frame without coefficients past its byte bound",
            })
    }

    /// [`Encoder::encode_placed`] at `qindex`, with coefficients if `coefficients`; none if
    /// the frame's OBUs would be more than its bound.
    fn lean_attempt<T: Sample>(
        &self,
        picture: &Picture<'_>,
        (kept, room): (&Kept<T>, &mut Stored<T>),
        saved: Option<&Cdfs>,
        (qindex, coefficients): (u8, bool),
        places: &Places,
    ) -> Result<Option<Placed>, Error> {
        let cdfs = match saved {
            Some(saved) => saved.loaded(),
            None => Cdfs::new(qindex),
        };
        let source = self.source(picture)?;
        let frame = self.bare_frame(qindex);
        let mut filters = self.known_filters(&frame);
        filters.order = places.order;
        let (width, rows) = frame.padded();
        if !room.frame.is(width, rows) {
            room.frame = Frame::new(width, rows);
        }
        room.coarse = std::mem::take(&mut room.coarse).sized(width, rows);
        let missing = Error::Invalid {
            at: 0,
            what: "AV1 encoder reference planes",
        };
        let last = kept.frames.get(places.last).ok_or(missing.clone())?;
        let back = match places.back {
            Some(place) => Some(kept.frames.get(place).ok_or(missing)?),
            None => None,
        };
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
