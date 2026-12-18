use super::*;

/// A Vulkan device of `vendor_id` and NVIDIA's own driver whose driver offers VP9's decoding as
/// `offers` says: with its extension and a profile, with the bit alone, or not at all.
fn vulkan(vendor_id: u32, offers: Option<bool>) -> pieria_gpu::Device {
    with_driver(vendor_id, Some("nvidia-proprietary"), offers)
}

/// The same with the driver `id` names, or none named.
fn with_driver(vendor_id: u32, id: Option<&str>, offers: Option<bool>) -> pieria_gpu::Device {
    let profile = pieria_gpu::Profile {
        profile: "profile-0".to_owned(),
        chroma: "4:2:0".to_owned(),
        bit_depth: 8,
        min_coded_extent: [128, 128],
        max_coded_extent: [8192, 8192],
        max_dpb_slots: 16,
        max_active_references: 16,
        dpb_and_output: vec!["coincide".to_owned()],
        picture_formats: Vec::new(),
        dpb_formats: Vec::new(),
        encode: None,
    };
    let video = offers.map(|extension| pieria_gpu::Operation {
        operation: "decode-vp9".to_owned(),
        extension,
        profiles: if extension { vec![profile] } else { Vec::new() },
    });
    pieria_gpu::Device {
        name: "a GPU".to_owned(),
        vendor: String::new(),
        vendor_id,
        device_id: 1,
        kind: "discrete".to_owned(),
        api_version: "1.4.0".to_owned(),
        driver: id.map(|id| pieria_gpu::DriverInfo {
            id: id.to_owned(),
            name: String::new(),
            info: String::new(),
            version: String::new(),
        }),
        pci_bus: None,
        video: video.into_iter().collect(),
        unknown_operations: Vec::new(),
        problems: Vec::new(),
    }
}

/// A render node whose driver describes itself as `vendor` and lists VP9 decoding if
/// `decodes`.
fn node(vendor: &str, status: DeviceStatus, decodes: bool) -> pieria_vaapi::Device {
    let decode = pieria_vaapi::Decode {
        formats: vec!["4:2:0".to_owned()],
        max_width: Some(4096),
        max_height: Some(4096),
    };
    pieria_vaapi::Device {
        node: "renderD128".to_owned(),
        pci_bus: None,
        status,
        detail: None,
        api_version: Some("1.24".to_owned()),
        vendor: Some(vendor.to_owned()),
        profiles: vec![pieria_vaapi::Profile {
            profile: "vp9-profile0".to_owned(),
            entrypoints: vec!["decode".to_owned()],
            decode: decodes.then_some(decode),
        }],
        problems: Vec::new(),
    }
}

const IHD: &str = "Intel iHD driver for Intel(R) Gen Graphics - 26.3.5 ()";

#[test]
fn takes_vp9_only_to_drivers_seen_to_decode_it_exactly() {
    // NVIDIA's Vulkan driver offering VP9 by default.
    assert!(vulkan_exact(&vulkan(0x10DE, Some(true))));
    assert!(!vulkan_exact(&vulkan(0x10DE, Some(false))));
    assert!(!vulkan_exact(&vulkan(0x10DE, None)));
    // NVIDIA's GPUs through Mesa's NVK, or a driver that doesn't name itself, never.
    assert!(!vulkan_exact(&with_driver(
        0x10DE,
        Some("mesa-nvk"),
        Some(true)
    )));
    assert!(!vulkan_exact(&with_driver(0x10DE, None, Some(true))));
    // Intel's (behind its debug switch) and AMD's never, whatever they offer.
    assert!(!vulkan_exact(&with_driver(
        0x8086,
        Some("intel-mesa"),
        Some(true)
    )));
    assert!(!vulkan_exact(&with_driver(
        0x1002,
        Some("mesa-radv"),
        Some(true)
    )));
    // Intel's iHD VA-API driver, started and listing VP9 decoding.
    assert!(vaapi_exact(&node(IHD, DeviceStatus::Available, true)));
    assert!(!vaapi_exact(&node(IHD, DeviceStatus::Available, false)));
    assert!(!vaapi_exact(&node(IHD, DeviceStatus::NoDriver, true)));
    // AMD's VA-API driver, and Intel's older i965, weren't checked.
    let mesa = "Mesa Gallium driver 25.2.8 for AMD Radeon Graphics";
    assert!(!vaapi_exact(&node(mesa, DeviceStatus::Available, true)));
    let i965 = "Intel i965 driver for Intel(R) Gen Graphics - 2.4.1";
    assert!(!vaapi_exact(&node(i965, DeviceStatus::Available, true)));
}

#[test]
fn routes_vp9_to_vulkan_video_first_then_vaapi() {
    let never = || -> Vec<bool> { panic!("asked what the choice doesn't depend on") };
    let route = |device, vulkan: &dyn Fn() -> Vec<bool>, va: &dyn Fn() -> Vec<bool>| {
        route(device, vulkan, va).map_err(|f| f.code)
    };
    // The first exact Vulkan device, ahead of any render node.
    let vulkan = || vec![false, true, true];
    assert_eq!(route(None, &vulkan, &never), Ok(Route::Vulkan(1)));
    assert_eq!(route(Some(2), &vulkan, &never), Ok(Route::Vulkan(2)));
    // `--device` numbers Vulkan's devices: one that isn't exact is refused, never VA-API.
    assert_eq!(route(Some(0), &vulkan, &never), Err(4));
    assert_eq!(route(Some(5), &vulkan, &never), Err(4));
    // No exact Vulkan device: the first exact render node.
    let none = || vec![false, false];
    assert_eq!(
        route(None, &none, &|| vec![false, true]),
        Ok(Route::Vaapi(1))
    );
    assert_eq!(route(Some(0), &none, &never), Err(4));
    // Neither: refused, with the reason.
    let refused = super::route(None, &none, &|| vec![false]).unwrap_err();
    assert_eq!((refused.code, refused.message.as_str()), (4, UNCHOSEN));
    assert_eq!(route(None, &Vec::new, &Vec::new), Err(4));
}

#[test]
fn processes_vp9_under_auto_only_on_an_exact_vulkan_device() {
    let never = || -> Vec<bool> { panic!("asked what the choice doesn't depend on") };
    let exact = || vec![false, true];
    let processed = |asked, codec, device, exact: &dyn Fn() -> Vec<bool>| {
        processed_device((asked, Api::Vulkan), codec, device, exact).map_err(|f| f.code)
    };
    assert_eq!(processed(Api::Auto, Codec::Vp9, None, &exact), Ok(Some(1)));
    assert_eq!(
        processed(Api::Auto, Codec::Vp9, Some(1), &exact),
        Ok(Some(1))
    );
    assert_eq!(processed(Api::Auto, Codec::Vp9, Some(0), &exact), Err(4));
    let refused = processed_device((Api::Auto, Api::Vulkan), Codec::Vp9, None, &|| vec![false]);
    assert_eq!(refused.map_err(|f| f.message), Err(UNPROCESSED.to_owned()));
    // `--api vulkan` named, or another codec: the device as given, nothing asked.
    assert_eq!(processed(Api::Vulkan, Codec::Vp9, None, &never), Ok(None));
    assert_eq!(
        processed(Api::Auto, Codec::Av1, Some(3), &never),
        Ok(Some(3))
    );
    let unprocessed = processed_device((Api::Auto, Api::Auto), Codec::Vp9, None, &never);
    assert_eq!(unprocessed.map_err(|f| f.code), Ok(None));
}
