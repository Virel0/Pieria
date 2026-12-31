//! Taking pictures: samples of 16 bits, planes handed over, or a picture read where someone
//! else holds it.

use std::sync::Arc;

use pieria_core::Error;
use pieria_videnc::picture::Shared;

use super::Gop;
use crate::encoder::flow::INVALID;
use crate::encoder::{Encoded, Picture};
use crate::order::Order;
use crate::planes_in::{Given, Planes};

impl Gop {
    /// Takes the next picture and gives the temporal units that are ready, in order, each
    /// showing one picture: none while a group fills, several once it is coded.
    ///
    /// A picture of another size, or with a sample past the depth, is refused and changes
    /// nothing. After any other error, here or in [`Gop::flush`], the pictures whose units
    /// weren't given yet are lost, and the next one starts the sequence anew as a key frame.
    pub fn push(&mut self, picture: &Picture<'_>) -> Result<Vec<Encoded>, Error> {
        if !self.encoder.ordered {
            return Ok(vec![self.encode(picture)?]);
        }
        self.encoder.check(picture)?;
        let pushed = self.take(picture);
        self.sound(pushed)
    }

    /// `made`, what coding gave; after an error nothing waits and a key frame is next, as
    /// the frames to predict from may be half replaced.
    pub(super) fn sound<T>(&mut self, made: Result<T, Error>) -> Result<T, Error> {
        if made.is_err() {
            self.between.held.clear();
            self.between.late.clear();
            self.start_group();
        }
        made
    }

    /// [`Gop::push`] for a picture that passed its checks.
    fn take(&mut self, picture: &Picture<'_>) -> Result<Vec<Encoded>, Error> {
        let held = self.between.held.len() as u32;
        if !self.fresh || self.since_key.saturating_add(held) >= self.key_interval {
            let mut out = self.flush()?;
            self.encoder.order = Some(Order {
                hint: 0,
                show: true,
                refresh: u8::MAX,
                slots: [0; 7],
                primary: None,
                two: false,
                skip_mode: false,
            });
            let coded = self.encode_one(picture);
            self.encoder.order = None;
            out.push(coded?);
            self.between.bear = self.between.bear.min(2);
            self.between.left = 0;
            self.between.shown = 0;
            self.between.cdfs = Default::default();
            let [first, ..] = &mut self.between.cdfs;
            *first = self.cdfs.take().map(Arc::from);
            return Ok(out);
        }
        let mut planes = self.blank();
        planes.fill([picture.y, picture.u, picture.v])?;
        self.hold(Given::Own(planes))
    }

    /// [`Gop::push`] for a picture whose planes are handed over: `planes` then holds others,
    /// for a later picture, their samples of no use. Of 10 bits, a sample past the depth is
    /// an error only once the picture is coded.
    pub fn push_planes(&mut self, planes: &mut Planes) -> Result<Vec<Encoded>, Error> {
        let held = self.between.held.len() as u32;
        let key = !self.fresh || self.since_key.saturating_add(held) >= self.key_interval;
        if key || !self.encoder.ordered {
            let [y, u, v] = &planes.wide();
            return self.push(&Picture { y, u, v });
        }
        let blank = self.blank();
        self.encoder.takes(planes)?;
        self.hold(Given::Own(std::mem::replace(planes, blank)))
    }

    /// [`Gop::push`] for a picture of 8 bits that is read where it lies, and let go of once
    /// it is coded.
    pub fn push_shared(&mut self, picture: Arc<dyn Shared>) -> Result<Vec<Encoded>, Error> {
        let sizes = self.encoder.sizes();
        let whole = sizes.iter().enumerate().all(|(plane, &(w, h))| {
            let (samples, stride) = picture.plane(plane);
            stride >= w && samples.len() >= stride * (h - 1) + w
        });
        if !whole || self.encoder.settings().bit_depth != 8 {
            return Err(INVALID);
        }
        let held = self.between.held.len() as u32;
        let key = !self.fresh || self.since_key.saturating_add(held) >= self.key_interval;
        if !key && self.encoder.ordered {
            return self.hold(Given::Shared(picture));
        }
        let mut planes = [0, 1, 2].into_iter().zip(sizes).map(|(plane, (w, h))| {
            let (samples, stride) = picture.plane(plane);
            let rows = samples.chunks(stride).take(h);
            rows.flat_map(|row| row.iter().take(w).map(|&s| s.into()))
                .collect()
        });
        let [y, u, v]: [Vec<u16>; 3] = std::array::from_fn(|_| planes.next().unwrap_or_default());
        self.push(&Picture {
            y: &y,
            u: &u,
            v: &v,
        })
    }

    /// Planes for a picture.
    fn blank(&mut self) -> Planes {
        let depth = self.encoder.settings().bit_depth;
        let spare = self.between.spare.pop();
        spare.unwrap_or_else(|| Planes::new(depth))
    }

    /// Holds a picture for its group, coded once it is full.
    fn hold(&mut self, picture: Given) -> Result<Vec<Encoded>, Error> {
        self.between.held.push(picture);
        let count = self.between.bear.clamp(1, self.between.size);
        if self.between.held.len() < count {
            return Ok(Vec::new());
        }
        let coded = self.group(count);
        self.sound(coded)
    }
}
