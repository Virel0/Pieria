//! Where Dolby Vision profile 5 is decoded and its pass runs (the `dolby-vision-5` feature,
//! docs/decisions/dolby-vision-profile-5.md): Vulkan Video's decoder does both on its GPU; of
//! VA-API's the pictures go through host memory to a Vulkan device on the same GPU, as NVDEC's and
//! the processor's do.

use pieria_core::Limits;
use pieria_dolby_vision::{Mastering, Rpus};
use pieria_gpu::decode::Codec;
use pieria_headers::{Colour as Described, nal};

use crate::Failure;
use crate::gpu_decode::nvdec::Api;
use crate::gpu_decode::process::PROFILE_5_OUT;
use crate::gpu_decode::vaapi;
use crate::transcode::encode;
use crate::transcode::options::Options;
use crate::transcode::placement::Placement;

/// The interface `auto` has it decoded through: Vulkan Video where its driver decodes H.265, on the
/// device `--device` names if it does; VA-API where a driver does and there is a Vulkan device on
/// its GPU; else the processor.
pub(crate) fn api(o: &Options) -> Api {
    let device = o.encoder.device;
    let vulkan = vaapi::vulkan_device_offers(device, Codec::H265, &Limits::default());
    // With a `--device`, that numbers Vulkan's.
    let through_vaapi = || device.is_none() && node(o).is_some() && beside_node(o).is_ok();
    settled(vulkan, &through_vaapi)
}

/// [`api`], where `vulkan` decodes it and where VA-API and a Vulkan device do.
fn settled(vulkan: bool, through_vaapi: &dyn Fn() -> bool) -> Api {
    match vulkan {
        true => Api::Vulkan,
        false if through_vaapi() => Api::Vaapi,
        false => Api::Cpu,
    }
}

/// The render node VA-API decodes it on: the one `--device` names, or the first whose driver decodes
/// H.265 of 10 bits.
pub(crate) fn node(o: &Options) -> Option<usize> {
    o.encoder.device.or_else(|| {
        let devices = pieria_vaapi::capabilities().devices;
        devices.iter().position(|d| {
            let mut profiles = d.profiles.iter();
            profiles.any(|p| p.profile == "hevc-main-10" && p.decode.is_some())
        })
    })
}

/// The Vulkan device on [`node`]'s GPU, for the pass.
pub(crate) fn beside_node(o: &Options) -> Result<usize, Failure> {
    encode::processed_beside(Some(Placement::Vaapi(node(o))), &o.encoder)
}

/// What the pictures its pass makes are, as a container says it.
pub(crate) fn hdr10() -> pieria_probe::Colour {
    let Described {
        primaries,
        transfer,
        matrix,
        full_range,
    } = PROFILE_5_OUT;
    pieria_probe::Colour {
        primaries,
        transfer,
        matrix,
        full_range: Some(full_range),
    }
}

/// The display H.265's `unit` says the stream was mastered on, if it is a Dolby Vision RPU that reads.
pub(crate) fn display(unit: &[u8]) -> Option<Mastering> {
    let (head, rpu) = unit.split_at_checked(2)?;
    let is_rpu = head.first().map(|h| h >> 1 & 0x3F) == Some(62);
    let step = is_rpu.then(|| Rpus::new().next(&nal::rbsp(rpu)))?.ok()?;
    Some(step.mastering)
}

/// `display` as HDR10 says it. An RPU gives its light alone, so its primaries are BT.2020's, which the
/// pictures have, in H.265's steps of 0.00002 and order: green, blue and red; and its white is D65.
pub(crate) fn mastering(display: Mastering) -> Option<pieria_hevcenc::Mastering> {
    let steps = |light: f64| {
        let steps = (light * 10_000.0).round();
        (0.0..=f64::from(u32::MAX))
            .contains(&steps)
            .then_some(steps as u32)
    };
    Some(pieria_hevcenc::Mastering {
        primaries: [[8_500, 39_850], [6_550, 2_300], [35_400, 14_600]],
        white: [15_635, 16_450],
        luminance: [steps(display.peak)?, steps(display.black)?],
    })
}

#[cfg(test)]
mod tests {
    use super::{Api, settled};

    #[test]
    fn auto_lands_on_what_takes_profile_5() {
        let through = |vulkan, vaapi: bool| settled(vulkan, &|| vaapi);
        assert_eq!(through(true, true), Api::Vulkan);
        assert_eq!(through(false, true), Api::Vaapi);
        assert_eq!(through(false, false), Api::Cpu);
    }
}
