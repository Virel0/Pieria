//! `pieria gpu-encode --api vaapi`: the same command through VA-API, on AMD and Intel GPUs.

use std::io;
use std::time::Instant;

use pieria_core::Limits;
use pieria_vaapi::encode::{self, Codec, EncodeError};

use super::{Options, Summary, rate, run_segments};
use crate::{Failure, open};

/// Encodes the input as the options say, through VA-API.
pub(super) fn encode(options: &Options) -> Result<Summary, Failure> {
    if options.av1 {
        return Err(Failure::new(
            4,
            "Pieria encodes AV1 through Vulkan Video, not VA-API: use --api vulkan",
        ));
    }
    let started = Instant::now();
    let settings = &options.settings;
    let mut input = open(&options.input)?;
    let codec = match (options.h265, options.p010) {
        (false, _) => Codec::H264,
        (true, false) => Codec::Hevc,
        (true, true) => Codec::Hevc10,
    };
    let mut encoder =
        encode::open(codec, options.device, settings, &Limits::default()).map_err(failure)?;
    let run = run_segments(options, &mut input, started, &mut |next, out| {
        encoder.encode_segment(next, out).map_err(failure)
    })?;
    let plan = *encoder.plan();
    let (qp, bitrate) = rate(settings);
    Ok(Summary {
        api: "vaapi",
        device: encoder.device_name().to_owned(),
        codec: plan.codec.name(),
        width: settings.width,
        height: settings.height,
        coded_width: plan.coded_extent[0],
        coded_height: plan.coded_extent[1],
        fps: format!("{}/{}", settings.frame_rate[0], settings.frame_rate[1]),
        level: level(plan.codec, plan.level_idc),
        tuning: None,
        headers: Some(plan.headers.name()),
        low_power: Some(plan.low_power),
        quality_level: settings.quality_level,
        rate_control: settings.rate_control.name(),
        qp,
        bitrate,
        max_bitrate: bitrate.map(|_| plan.max_bitrate),
        gop: settings.gop,
        parameters_overridden: false,
        segments: run.segments,
        frames: run.frames,
        bytes: run.bytes,
        wall_seconds: started.elapsed().as_secs_f64(),
        encode_seconds: run.encode_seconds,
        setup_seconds: run.setup_seconds,
    })
}

/// A level as its number: H.264's `level_idc` is ten times it, H.265's thirty times.
pub(super) fn level(codec: Codec, idc: u8) -> String {
    if codec == Codec::H264 {
        format!("{}.{}", idc / 10, idc % 10)
    } else {
        format!("{}.{}", idc / 30, idc % 30 / 3)
    }
}

/// The exit status and message for a VA-API encoding error, as for Vulkan's.
pub(super) fn failure(e: EncodeError) -> Failure {
    let code = match e {
        EncodeError::Invalid(_) => 2,
        EncodeError::NoLibrary | EncodeError::Unsupported(_) => 4,
        EncodeError::Input(io::ErrorKind::UnexpectedEof) => 5,
        EncodeError::Input(_) => 3,
        EncodeError::Write(_) => 1,
        _ => 5,
    };
    let message = match e {
        EncodeError::Input(io::ErrorKind::UnexpectedEof) => {
            "the input ends part way through a picture".to_owned()
        }
        e => e.to_string(),
    };
    Failure::new(code, message)
}
