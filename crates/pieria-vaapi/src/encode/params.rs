//! The buffers one picture is encoded with, as plain values: what the encoding loop hands to a
//! [`Hardware`](super::stream::Hardware), built from the plan and the picture's place.

use pieria_gpu::encode::{Picture, RateControl};

use super::h264::{self, Targets};
use super::plan::{Codec, Headers, Plan};
use crate::ffi::enc::{
    Misc, MiscFrameRate, MiscHrd, MiscQualityLevel, MiscRateControl, misc, packed_type,
};
use crate::ffi::enc_h264::{PictureParameter, SequenceParameter, SliceParameter};

/// One buffer a picture is encoded with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Param {
    H264Sequence(Box<SequenceParameter>),
    H264Picture(Box<PictureParameter>),
    H264Slice(Box<SliceParameter>),
    /// A packed header: its `VAEncPackedHeaderType`, its bytes, its length in bits, and whether
    /// the bytes already carry emulation prevention.
    Packed {
        kind: u32,
        data: Vec<u8>,
        bits: u32,
        emulation_prevented: bool,
    },
    RateControl(Misc<MiscRateControl>),
    FrameRate(Misc<MiscFrameRate>),
    Hrd(Misc<MiscHrd>),
    QualityLevel(Misc<MiscQualityLevel>),
}

/// A whole NAL unit as a packed header, emulation prevention already in.
fn packed_unit(kind: u32, unit: Vec<u8>) -> Param {
    let bits = u32::try_from(unit.len().saturating_mul(8)).unwrap_or(u32::MAX);
    Param::Packed {
        kind,
        data: unit,
        bits,
        emulation_prevented: true,
    }
}

/// The parameter sets Pieria writes for `plan`, as Annex B: handed to the driver as packed
/// headers, or, where the driver writes the headers, put before IDR pictures the driver wrote
/// without them.
pub(crate) fn parameter_sets(plan: &Plan) -> Vec<u8> {
    match plan.codec {
        Codec::H264 => [h264::sps(plan), h264::pps(plan)].concat(),
    }
}

/// The buffers for `picture`, encoded into `targets`: at an IDR picture the sequence
/// parameters and the rate control, then the picture and slice parameters, each followed by
/// its packed header where Pieria writes them.
pub(crate) fn picture_params(plan: &Plan, picture: &Picture, targets: &Targets) -> Vec<Param> {
    let mut params = Vec::with_capacity(10);
    let pieria = plan.headers == Headers::Pieria;
    let sets = pieria || plan.headers == Headers::ParameterSets;
    if picture.idr {
        params.push(Param::H264Sequence(Box::new(h264::sequence_parameter(
            plan,
        ))));
        params.extend(sequence_misc(plan));
        if sets {
            params.push(packed_unit(packed_type::SEQUENCE, h264::sps(plan)));
        }
    }
    params.push(Param::H264Picture(Box::new(h264::picture_parameter(
        plan, picture, targets,
    ))));
    if sets && picture.idr {
        params.push(packed_unit(packed_type::PICTURE, h264::pps(plan)));
    }
    params.push(Param::H264Slice(Box::new(h264::slice_parameter(
        plan, picture, targets,
    ))));
    if pieria {
        let (data, bits) = h264::slice_header(plan, picture);
        params.push(Param::Packed {
            kind: packed_type::SLICE,
            data,
            bits,
            emulation_prevented: false,
        });
    }
    params
}

/// The misc parameters a sequence starts with: rate control, frame rate and a one-second
/// buffer starting half full where the rate is controlled, and the quality level if one was
/// asked for.
fn sequence_misc(plan: &Plan) -> Vec<Param> {
    let mut params = Vec::new();
    let peak = u32::try_from(plan.max_bitrate).unwrap_or(u32::MAX);
    let target = match plan.settings.rate_control {
        RateControl::ConstantQp(_) => None,
        RateControl::Cbr(_) => Some(100),
        RateControl::Vbr(_) => Some(50),
    };
    if let Some(target_percentage) = target {
        params.push(Param::RateControl(Misc {
            type_: misc::RATE_CONTROL,
            data: MiscRateControl {
                bits_per_second: peak,
                target_percentage,
                window_size: 1000,
                ..MiscRateControl::default()
            },
        }));
        params.push(Param::Hrd(Misc {
            type_: misc::HRD,
            data: MiscHrd {
                initial_buffer_fullness: peak / 2,
                buffer_size: peak,
                ..MiscHrd::default()
            },
        }));
        if let Some(framerate) = plan.va_frame_rate() {
            params.push(Param::FrameRate(Misc {
                type_: misc::FRAME_RATE,
                data: MiscFrameRate {
                    framerate,
                    ..MiscFrameRate::default()
                },
            }));
        }
    }
    if plan.settings.quality_level > 0 {
        params.push(Param::QualityLevel(Misc {
            type_: misc::QUALITY_LEVEL,
            data: MiscQualityLevel {
                quality_level: plan.settings.quality_level,
                ..MiscQualityLevel::default()
            },
        }));
    }
    params
}

#[cfg(test)]
mod tests {
    use pieria_gpu::encode::{RateControl, picture};

    use super::*;
    use crate::encode::plan::{Caps, plan};
    use crate::encode::testing::{full, settings};
    use crate::ffi::enc::packed;

    fn kinds(params: &[Param]) -> Vec<u32> {
        params
            .iter()
            .filter_map(|p| match p {
                Param::Packed { kind, .. } => Some(*kind),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn sends_packed_slice_headers_only_at_constant_qp() {
        let caps = Caps {
            packed_headers: packed::SEQUENCE | packed::PICTURE | packed::SLICE,
            ..full()
        };
        let targets = Targets {
            reconstructed: 1,
            reference: None,
            coded: 2,
        };
        let idr = picture(0, 0, 6);
        let cbr = plan(
            &settings(640, 360, RateControl::Cbr(2_000_000)),
            Codec::H264,
            &caps,
            false,
        )
        .unwrap();
        let sent = picture_params(&cbr, &idr, &targets);
        assert_eq!(kinds(&sent), [packed_type::SEQUENCE, packed_type::PICTURE]);
        let qp = plan(
            &settings(640, 360, RateControl::ConstantQp(20)),
            Codec::H264,
            &caps,
            false,
        )
        .unwrap();
        let sent = picture_params(&qp, &idr, &targets);
        assert_eq!(
            kinds(&sent),
            [
                packed_type::SEQUENCE,
                packed_type::PICTURE,
                packed_type::SLICE
            ]
        );
    }
}
