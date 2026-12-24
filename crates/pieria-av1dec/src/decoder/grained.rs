//! A frame to hand on with film grain ([`Grained`]), made by whichever thread comes to it first
//! once the frame is decoded.

use std::sync::{Arc, OnceLock};

use pieria_core::{Error, Limits};
use pieria_headers::av1::FilmGrain;

use super::setup::Stored;
use crate::grain::{apply, fits};
use crate::output::write;
use crate::picture::{Image, of_either};
use crate::pool::Pools;
use crate::tools::{Tool, Tools};

/// A frame handed on with film grain.
#[derive(Debug)]
pub(super) struct Grained {
    stored: Arc<Stored>,
    grain: FilmGrain,
    /// Whether the stream holds RGB (`MC_IDENTITY`).
    identity: bool,
    limits: Limits,
    pools: Pools,
    /// The frame's bytes as they are handed on.
    made: OnceLock<Result<Vec<u8>, Error>>,
}

impl Grained {
    /// `stored` with `grain`, if that is within `limits`.
    pub(super) fn new(
        stored: Arc<Stored>,
        grain: FilmGrain,
        identity: bool,
        limits: Limits,
        pools: Pools,
    ) -> Result<Self, Error> {
        let shape = stored.picture.shape;
        let [width, height] = stored.size();
        Image::fits(width, height, shape.bit_depth, shape.monochrome, &limits)?;
        fits(width, shape.monochrome, &limits)?;
        Ok(Self {
            stored,
            grain,
            identity,
            limits,
            pools,
            made: OnceLock::new(),
        })
    }

    /// Whether the frame is decoded, so that the grain can be added.
    pub(super) fn is_ready(&self) -> bool {
        self.stored.picture.is_whole()
    }

    /// Whether it is made.
    pub(super) fn is_made(&self) -> bool {
        self.made.get().is_some()
    }

    /// Its bytes, made now if they aren't yet.
    pub(super) fn bytes(&self) -> Result<&[u8], Error> {
        let made = self.made.get_or_init(|| self.make());
        made.as_deref().map_err(Clone::clone)
    }

    fn make(&self) -> Result<Vec<u8>, Error> {
        let picture = self.stored.picture.view();
        let mut copy = picture.copy_within(&self.limits, &self.pools)?;
        of_either!(&mut copy, p => apply(&self.grain, p, self.identity, &self.limits))?;
        let copy = copy.view();
        let mut out = self.pools.bytes.take(of_either!(&copy, p => p.bytes()));
        of_either!(&copy, p => write(p, &mut out));
        Ok(out)
    }

    /// Counts what the grain uses, where it changes samples: some plane has scaling points.
    pub(super) fn count(&self, tools: &mut Tools) {
        let grain = &self.grain;
        let luma = grain.num_y_points > 0;
        let any = luma || grain.num_cb_points > 0 || grain.num_cr_points > 0;
        tools.hit_if(any, Tool::FilmGrain);
        tools.hit_if(any && grain.overlap_flag, Tool::FilmGrainOverlap);
        let from_luma = luma && grain.chroma_scaling_from_luma;
        tools.hit_if(from_luma, Tool::FilmGrainChromaFromLuma);
        tools.hit_if(any && !grain.update_grain, Tool::FilmGrainFromReference);
    }
}

impl Drop for Grained {
    fn drop(&mut self) {
        if let Some(Ok(bytes)) = self.made.take() {
            self.pools.bytes.put(bytes);
        }
    }
}
