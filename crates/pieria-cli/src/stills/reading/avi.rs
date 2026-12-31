//! An AVI file's video frames, in decode order with the times they're shown at, as
//! `pieria_remux` works them out: AVI stores none.

use std::cell::OnceCell;
use std::fs::File;
use std::ops::ControlFlow;

use pieria_avi::{Avi, Index, Keyframe};
use pieria_core::{Error, Limits};
use pieria_remux::{Start, Tracks, each_packet};

use super::{Coded, scaled_ns};

/// An AVI file, read, and the place of its video stream.
pub(super) struct AviVideo {
    avi: Avi,
    index: Index,
    stream: usize,
    /// The length of a frame and the ticks a second it is counted in.
    clock: (u32, u32),
    /// The keyframes, once a start among them was asked for.
    keyframes: OnceCell<Vec<Keyframe>>,
}

impl AviVideo {
    /// Reads `file` for its video stream `id`.
    pub(super) fn read(file: &File, id: u64, limits: &Limits) -> Result<Self, Error> {
        let avi = pieria_avi::read(file, limits)?;
        let index = pieria_avi::read_index(file, &avi, limits)?;
        let stream = usize::try_from(id).unwrap_or(usize::MAX);
        let clock = avi
            .streams
            .get(stream)
            .map_or((1, 1), |s| (s.scale, s.rate));
        Ok(Self {
            avi,
            index,
            stream,
            clock,
            keyframes: OnceCell::new(),
        })
    }

    /// The file, as the video's units are read from it.
    pub(super) fn file(&self) -> pieria_remux::File<'_> {
        pieria_remux::File::Avi(&self.avi, &self.index)
    }

    /// `ticks` in nanoseconds.
    fn ns(&self, ticks: i64) -> i64 {
        scaled_ns(ticks, (1, u64::from(self.clock.1)))
    }

    /// Where reading starts for a picture shown at `target`: the last keyframe shown by then.
    fn start(&self, file: &File, target: i64, limits: &Limits) -> Result<Option<Start>, Error> {
        let list = match self.keyframes.get() {
            Some(list) => list,
            None => {
                let list =
                    pieria_avi::keyframes(file, &self.avi, &self.index, self.stream, limits)?;
                self.keyframes.get_or_init(|| list)
            }
        };
        let pts = |k: &Keyframe| {
            let ticks = k.time.saturating_mul(u64::from(self.clock.0));
            i64::try_from(ticks).unwrap_or(i64::MAX)
        };
        let by_then = list.iter().filter(|k| self.ns(pts(k)) <= target);
        Ok(by_then.max_by_key(|k| k.time).map(|k| Start {
            at: k.offset,
            keyframe_pts: pts(k),
        }))
    }

    /// Calls `each` with every frame, as [`super::Opened::each_frame`] does.
    pub(super) fn each_frame(
        &self,
        file: &File,
        from_ns: Option<i64>,
        limits: &Limits,
        each: &mut dyn FnMut(Coded) -> Result<ControlFlow<()>, Error>,
    ) -> Result<(), Error> {
        let start = match from_ns {
            Some(target) => self.start(file, target, limits)?,
            None => None,
        };
        let video = (&self.file(), self.stream as u64);
        let tick = (1, u64::from(self.clock.1));
        each_coded(file, video, start, tick, limits, each)
    }
}

/// Calls `each` with every frame of the video stream `id` of `read`, the file `source` holds, from
/// `start` or its start, its times in ticks of `tick` seconds.
pub(super) fn each_coded(
    source: &File,
    (read, id): (&pieria_remux::File<'_>, u64),
    start: Option<Start>,
    tick: (u64, u64),
    limits: &Limits,
    each: &mut dyn FnMut(Coded) -> Result<ControlFlow<()>, Error>,
) -> Result<(), Error> {
    let tracks = Tracks {
        video: id,
        audio: None,
        reorder_frames: 0,
        frame_rate: (1, 1),
        audio_samples: None,
    };
    each_packet(source, read, &tracks, start, limits, |p| {
        each(Coded {
            pts_ns: Some(scaled_ns(p.pts, tick)),
            keyframe: p.keyframe,
            data: p.data,
        })
    })
}
