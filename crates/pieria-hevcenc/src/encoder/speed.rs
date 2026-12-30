//! How much time an encoder takes over its pictures.

use std::sync::Arc;

use pieria_core::Error;

use super::{Encoder, Inner, Rate};

/// How much time is taken over a stream.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Speed {
    /// What the [`Rate`] has gone with it.
    #[default]
    Usual,
    /// Little enough for a slow processor to encode pictures as fast as they are played, for about
    /// a tenth more bits at the same VMAF, and nearly twice that at 1920x1080. For [`Rate::Bits`] alone.
    Live,
}

impl Encoder<'_> {
    /// Has the stream coded at `speed`, all of it: before the first picture.
    pub fn set_speed(&mut self, speed: Speed) -> Result<(), Error> {
        let (shape, pushed, rate) = match &mut self.inner {
            Inner::Eight(core) => (&mut core.shape, core.pushed, core.settings.rate),
            Inner::Ten(core) => (&mut core.shape, core.pushed, core.settings.rate),
        };
        let live = speed == Speed::Live;
        if pushed > 0 || (live && !matches!(rate, Rate::Bits { .. })) {
            return Err(Error::Invalid {
                at: 0,
                what: "a speed after the first picture, or a live one without a bit rate",
            });
        }
        Arc::make_mut(shape).live(live, rate);
        Ok(())
    }
}
