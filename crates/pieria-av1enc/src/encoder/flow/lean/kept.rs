//! What a sequence keeps between its frames coded this way, and how the encoder codes one.

use std::sync::Mutex;

use pieria_core::Error;

use super::{Lean, Window};
use crate::cdf::Cdfs;
use crate::coarse::Coarse;
use crate::encoder::tiled::Coding;
use crate::encoder::{Encoded, Encoder, Picture};
use crate::lean::cell::Work;
use crate::lean::{Frame, Sample, source};
use crate::obu::{self, kind};
use crate::plane::Plane;

/// The frame a sequence predicts from, in planes of its samples' own size, and the buffers
/// its frames are coded in.
#[derive(Debug, Default)]
pub(crate) struct Kept<T> {
    /// The frame before, its borders filled.
    reference: Frame<T>,
    /// The small copies of its luma plane.
    coarse: Coarse,
    /// The planes the next frame is reconstructed in, and its small copies.
    room: Frame<T>,
    small: Coarse,
    /// The picture's superblocks and the threads' buffers, between frames.
    squares: Mutex<Vec<source::Square<T>>>,
    works: Mutex<Vec<Work<T>>>,
    /// The filters' windows.
    windows: Mutex<Vec<Window<T>>>,
}

impl<T: Sample> Clone for Kept<T> {
    /// The frame to predict from, without the buffers.
    fn clone(&self) -> Self {
        Self {
            reference: self.reference.clone(),
            coarse: self.coarse.clone(),
            ..Self::default()
        }
    }
}

impl<T: Sample> Kept<T> {
    /// Takes `planes`, the reconstruction of a frame of which `shown` columns and rows
    /// show, coded some other way, as the frame to predict from.
    pub(crate) fn refer(&mut self, planes: &[Plane; 3], shown: (usize, usize)) {
        let [luma, ..] = planes;
        let (width, rows) = (luma.width(), luma.rows());
        if !self.reference.is(width, rows) {
            self.reference = Frame::new(width, rows);
        }
        for (k, bands) in self.reference.rows_mut().iter_mut().enumerate() {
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
        let [luma, ..] = &self.reference.planes;
        self.coarse = Coarse::of_lean(luma);
        for bands in &mut self.reference.rows_mut() {
            for (plane, band) in bands.iter_mut().enumerate() {
                let sub = plane.min(1);
                band.extend(shown.0.div_ceil(1 << sub), shown.1.div_ceil(1 << sub));
            }
        }
    }

    /// The `w` × `h` samples that show of `plane` of the frame to predict from, by rows.
    fn crop(&self, plane: usize, (w, h): (usize, usize)) -> Vec<u16> {
        let mut out = Vec::with_capacity(w * h);
        if let Some(p) = self.reference.planes.get(plane) {
            for y in 0..h {
                let row = p.from(0, y as i64).iter().take(w);
                out.extend(row.map(|&s| Into::<u16>::into(s)));
            }
        }
        out
    }
}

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
    ) -> Result<(Encoded, Cdfs), Error> {
        let cdfs = cdfs.filter(|_| self.layout.carry);
        let mut qindex = quantizer.max(1);
        loop {
            if let Some(coded) = self.lean_attempt(picture, kept, cdfs, (qindex, true))? {
                return Ok(coded);
            }
            if qindex == u8::MAX {
                break;
            }
            qindex = qindex.saturating_add((qindex / 2).max(32));
        }
        self.lean_attempt(picture, kept, cdfs, (u8::MAX, false))?
            .ok_or(Error::Invalid {
                at: 0,
                what: "AV1 encoder: a frame without coefficients past its byte bound",
            })
    }

    /// [`Encoder::encode_lean`] at `qindex`, with coefficients if `coefficients`; none if
    /// the frame's OBUs would be more than its bound, `kept` then being as it was.
    fn lean_attempt<T: Sample>(
        &self,
        picture: &Picture<'_>,
        kept: &mut Kept<T>,
        saved: Option<&Cdfs>,
        (qindex, coefficients): (u8, bool),
    ) -> Result<Option<(Encoded, Cdfs)>, Error> {
        let cdfs = match saved {
            Some(saved) => saved.loaded(),
            None => Cdfs::new(qindex),
        };
        let source = self.source(picture)?;
        let frame = self.bare_frame(qindex);
        let filters = self.known_filters(&frame);
        let (width, rows) = frame.padded();
        if !kept.room.is(width, rows) {
            kept.room = Frame::new(width, rows);
        }
        kept.small = std::mem::take(&mut kept.small).sized(width, rows);
        let lean = Lean {
            frame: &frame,
            picture: source,
            source: source::Source::new(
                source.planes,
                source.sizes,
                (rows / 64, width / 64),
                &kept.squares,
            ),
            reference: &kept.reference,
            coarse: &kept.coarse,
            forward: &self.forward,
            coefficients,
            effort: self.preset.effort(),
            coding: Coding {
                frame: &frame,
                layout: &self.layout,
                filters: &filters,
                cdfs: &cdfs,
                bound: self.bound(),
                inter: true,
                carried: saved.is_some(),
                threads: self.threads.get(),
            },
            works: &kept.works,
            windows: &kept.windows,
        };
        let written = lean.run(&mut kept.room, &mut kept.small);
        let Lean { source, coding, .. } = lean;
        source.finish();
        let written = written?.ok_or(Error::Thread)?;
        let Some((obus, saved)) = coding.assemble(written) else {
            return Ok(None);
        };
        std::mem::swap(&mut kept.coarse, &mut kept.small);
        std::mem::swap(&mut kept.reference, &mut kept.room);
        let sequence_header = self.header();
        let mut data = Vec::with_capacity(obus.len() + sequence_header.len() + 8);
        obu::obu(kind::TEMPORAL_DELIMITER, &[], &mut data);
        obu::obu(kind::SEQUENCE_HEADER, &sequence_header, &mut data);
        data.extend_from_slice(&obus);
        let encoded = Encoded {
            data,
            reconstruction: std::array::from_fn(|plane| match self.reconstruction {
                true => kept.crop(plane, frame.visible(plane)),
                false => Vec::new(),
            }),
            quantizer: qindex,
        };
        Ok(Some((encoded, saved)))
    }
}
