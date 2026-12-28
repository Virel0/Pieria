//! What the units pushed so far led to, in order ([`Event`]), and its counting and handing on.
//! On several threads the frames are decoded later than their units are read; each event waits
//! for its frame, so that the frames, the statistics and the errors come as on one thread.

use std::sync::Arc;

use pieria_headers::av1 as headers;

use super::grained::Grained;
use super::job::Report;
use super::setup::Stored;
use super::{Decoder, Sink};
use crate::error::DecodeError;
use crate::output::{Frame, write};
use crate::picture::of_either;

/// What a unit led to.
#[derive(Debug)]
pub(super) enum Event {
    /// A unit read, and how many frames the stream has passed over up to it.
    Read(u64),
    /// A unit dropped.
    Dropped,
    /// A frame decoded: how many of its references are missing, and what decoding it found.
    Decoded(u64, Report),
    /// A frame to hand on.
    Shown(Box<Showing>),
}

/// A frame to hand on, and how it is shown.
#[derive(Debug)]
pub(super) struct Showing {
    /// The frame, unless the stream never held it.
    stored: Option<Arc<Stored>>,
    /// The frame with its film grain, if it has any.
    grained: Option<Arc<Grained>>,
    render_size: [u32; 2],
    tag: Option<u64>,
    /// Whether it has film grain the caller asked not to add.
    grain_left_out: bool,
}

/// `MC_IDENTITY`, the `matrix_coefficients` of a stream that holds RGB.
const MC_IDENTITY: u8 = 0;

impl Decoder {
    /// The frame `shown` names, and how it is shown. Refuses grain past the limits.
    pub(super) fn showing(&self, shown: &headers::Shown) -> Result<Showing, DecodeError> {
        let stored = self.slots.get(usize::from(shown.slot)).cloned().flatten();
        let mut grained = None;
        let grain = &shown.film_grain;
        if let Some(stored) = stored
            .as_ref()
            .filter(|_| self.film_grain && grain.apply_grain)
        {
            let color = self.stream.sequence().map(|s| &s.color_config);
            let identity = color.is_some_and(|c| c.matrix_coefficients == MC_IDENTITY);
            let (limits, pools) = (self.limits, self.pools.clone());
            let frame = Grained::new(Arc::clone(stored), grain.clone(), identity, limits, pools)?;
            let frame = Arc::new(frame);
            if let Some(workers) = &self.workers {
                workers.queue.send_grained(Arc::clone(&frame))?;
            }
            grained = Some(frame);
        }
        Ok(Showing {
            stored,
            grained,
            render_size: [shown.render_size.0, shown.render_size.1],
            tag: self.tag,
            grain_left_out: grain.apply_grain && !self.film_grain,
        })
    }

    /// Settles the events whose frames are decoded, up to the first whose isn't; waits for
    /// that one too while there is no room for more, or for every one if `all`.
    pub(super) fn deliver(&mut self, sink: &mut Sink<'_>, all: bool) -> Result<(), DecodeError> {
        while let Some(event) = self.pending.front() {
            let ready = match event {
                Event::Decoded(_, report) => report.get().is_some(),
                // On one thread it is made as it is handed on.
                Event::Shown(showing) => {
                    let grained = showing.grained.as_ref();
                    self.workers.is_none() || grained.is_none_or(|g| g.is_made())
                }
                _ => true,
            };
            if !ready && !all && self.has_room() {
                break;
            }
            let settled = match self.pending.pop_front() {
                Some(event) => self.settle(event, sink),
                None => Ok(()),
            };
            if settled.is_err() {
                self.pending.clear();
                return settled;
            }
        }
        Ok(())
    }

    /// Whether the workers may take another frame, and the queue of events another unit's.
    fn has_room(&self) -> bool {
        self.workers.as_ref().is_none_or(|workers| {
            workers.pending < workers.window && self.pending.len() < 8 * workers.window
        })
    }

    fn settle(&mut self, event: Event, sink: &mut Sink<'_>) -> Result<(), DecodeError> {
        match event {
            Event::Read(skipped) => self.stats.skipped_pictures = skipped,
            Event::Dropped => self.stats.dropped_units += 1,
            Event::Decoded(missing, report) => {
                if let Some(workers) = &mut self.workers {
                    workers.queue.wait(|| report.get().is_some())?;
                    workers.pending -= 1;
                }
                self.stats.pictures += 1;
                self.stats.missing_references += missing;
                if let Some((found, tools)) = report.get() {
                    self.stats.damaged_tiles += found.damaged_tiles;
                    self.stats.untidy_tiles += found.untidy_tiles;
                    self.stats.concealed_blocks += found.concealed_blocks;
                    self.tools.add(tools);
                }
            }
            Event::Shown(showing) => self.show(&showing, sink)?,
        }
        Ok(())
    }

    /// Hands on a frame, which is decoded.
    fn show(&mut self, showing: &Showing, sink: &mut Sink<'_>) -> Result<(), DecodeError> {
        let Some(stored) = &showing.stored else {
            self.stats.missing_references += 1;
            return Ok(());
        };
        let wanted = self.wanted.as_mut().is_none_or(|wanted| wanted());
        let data = if !wanted {
            &[][..]
        } else if let Some(grained) = &showing.grained {
            grained.count(&mut self.tools);
            if let Some(workers) = &self.workers {
                workers.queue.wait_grained(grained)?;
            }
            grained.bytes()?
        } else {
            of_either!(&stored.picture.all(), p => write(p, &mut self.out));
            &self.out
        };
        let shape = stored.picture.shape;
        let frame = Frame {
            size: [shape.width as u32, shape.height as u32],
            render_size: showing.render_size,
            bit_depth: shape.bit_depth as u8,
            monochrome: shape.monochrome,
            data,
            order: self.shown,
            tag: showing.tag,
            grain_left_out: showing.grain_left_out,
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
