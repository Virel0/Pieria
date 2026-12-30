//! An ASF file's video frames, in decode order with the times they're shown at, as `pieria_remux`
//! works them out: ASF stores when they're decoded.

use std::fs::File;
use std::ops::ControlFlow;

use pieria_asf::Asf;
use pieria_core::{Error, Limits};

use super::Coded;
use super::avi::each_coded;

/// ASF's times are in milliseconds.
const TICK: (u64, u64) = (1, 1000);

/// Calls `each` with every frame of the video stream `id`, as [`super::Opened::each_frame`] does.
pub(super) fn each_frame(
    file: &File,
    (asf, id): (&Asf, u64),
    from_ns: Option<i64>,
    limits: &Limits,
    each: &mut dyn FnMut(Coded) -> Result<ControlFlow<()>, Error>,
) -> Result<(), Error> {
    let start = match from_ns {
        Some(ns) => pieria_remux::asf_start(file, asf, id, ns.div_euclid(1_000_000), limits)?,
        None => None,
    };
    let video = (&pieria_remux::File::Asf(asf), id);
    each_coded(file, video, start, TICK, limits, each)
}
