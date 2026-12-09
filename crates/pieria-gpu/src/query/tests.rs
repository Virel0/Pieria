use super::*;
use crate::driver::{DeviceAnswer, DriverAnswer, EncodeAnswer, Failure};

/// Made-up driver answers for one device per entry.
struct Fake(Vec<FakeDevice>);

struct FakeDevice {
    answer: DeviceAnswer,
    extensions: Vec<String>,
    operations: Result<u32, Failure>,
    caps: fn(&ProfileQuery) -> Result<Option<CapsAnswer>, Failure>,
    formats: Result<Formats, Failure>,
    problems: Vec<String>,
}

impl Driver for Fake {
    fn device_count(&self) -> usize {
        self.0.len()
    }
    fn extensions(&self, device: usize) -> &[String] {
        &self.0[device].extensions
    }
    fn problems(&self, device: usize) -> &[String] {
        &self.0[device].problems
    }
    fn properties(&self, device: usize) -> DeviceAnswer {
        self.0[device].answer.clone()
    }
    fn video_operations(&self, device: usize) -> Result<u32, Failure> {
        self.0[device].operations.clone()
    }
    fn video_capabilities(
        &self,
        device: usize,
        profile: &ProfileQuery,
    ) -> Result<Option<CapsAnswer>, Failure> {
        (self.0[device].caps)(profile)
    }
    fn video_formats(&self, device: usize, _: &ProfileQuery, _: Usage) -> Result<Formats, Failure> {
        self.0[device].formats.clone()
    }
}

const NV12: i32 = 1_000_156_003;

fn device(extensions: &[&str], operations: u32) -> FakeDevice {
    FakeDevice {
        answer: DeviceAnswer {
            name: "GPU".to_owned(),
            vendor_id: 0x10de,
            device_id: 0x2d04,
            kind: 2,
            api_version: (1 << 22) | (4 << 12) | 312,
            driver_version: (580 << 22) | (196 << 14) | (7 << 6),
            driver: Some(DriverAnswer {
                id: 4,
                name: "NVIDIA".to_owned(),
                info: "580.196.07".to_owned(),
            }),
            pci: Some([0, 1, 0, 0]),
        },
        extensions: extensions.iter().map(|&e| e.to_owned()).collect(),
        operations: Ok(operations),
        caps: |_| Ok(None),
        formats: Ok(Formats {
            formats: vec![NV12, NV12, 12345],
            cut: false,
        }),
        problems: Vec::new(),
    }
}

fn high_420_8_only(q: &ProfileQuery) -> Result<Option<CapsAnswer>, Failure> {
    let wanted = q.profile == 100 && q.chroma == 0x2 && q.bit_depth == 0x1;
    Ok(wanted.then_some(CapsAnswer {
        min_extent: [48, 16],
        max_extent: [4096, 4096],
        max_dpb_slots: 17,
        max_active_references: 16,
        decode_flags: 0x1 | 0x8,
        encode: Some(EncodeAnswer {
            rate_control_modes: 0x1 | 0x2 | 0x4 | 0x100,
            max_quality_levels: 7,
            max_bitrate: 800_000_000,
        }),
    }))
}

#[test]
fn describes_the_device_and_its_driver() {
    let report = report(&Fake(vec![device(&[], 0)]));
    let d = &report[0];
    assert_eq!(d.name, "GPU");
    assert_eq!(d.vendor, "nvidia");
    assert_eq!(d.kind, "discrete");
    assert_eq!(d.api_version, "1.4.312");
    let driver = d.driver.as_ref().unwrap();
    assert_eq!(driver.id, "nvidia-proprietary");
    assert_eq!(driver.version, "580.196.07");
    assert_eq!(d.pci_bus.as_deref(), Some("0000:01:00.0"));
    assert!(d.video.is_empty() && d.unknown_operations.is_empty() && d.problems.is_empty());
}

#[test]
fn asks_only_about_operations_whose_extension_is_listed() {
    let mut fake = device(&["VK_KHR_video_decode_h264"], 0x1 | 0x4_0000 | 0x100);
    fake.caps = high_420_8_only;
    let report = report(&Fake(vec![fake]));
    let d = &report[0];
    assert_eq!(d.unknown_operations, ["0x00000100"]);
    let names: Vec<_> = d
        .video
        .iter()
        .map(|o| (o.operation.as_str(), o.extension))
        .collect();
    assert_eq!(names, [("decode-h264", true), ("encode-av1", false)]);
    assert!(d.video[1].profiles.is_empty());
    let profile = &d.video[0].profiles;
    assert_eq!(profile.len(), 1);
    let p = &profile[0];
    assert_eq!(
        (p.profile.as_str(), p.chroma.as_str(), p.bit_depth),
        ("high", "4:2:0", 8)
    );
    assert_eq!(
        (p.min_coded_extent, p.max_coded_extent),
        ([48, 16], [4096, 4096])
    );
    assert_eq!((p.max_dpb_slots, p.max_active_references), (17, 16));
    assert_eq!(p.dpb_and_output, ["coincide", "0x00000008"]);
    assert_eq!(
        p.picture_formats,
        ["G8_B8R8_2PLANE_420_UNORM", "VkFormat(12345)"]
    );
    assert_eq!(p.dpb_formats, p.picture_formats);
    assert_eq!(p.encode, None, "a decoder has no rate control");
}

#[test]
fn reports_an_encoders_rate_control() {
    let mut fake = device(&["VK_KHR_video_encode_h264"], 0x1_0000);
    fake.caps = high_420_8_only;
    let report = report(&Fake(vec![fake]));
    let p = &report[0].video[0].profiles[0];
    assert!(p.dpb_and_output.is_empty());
    let encode = p.encode.as_ref().unwrap();
    assert_eq!(
        encode.rate_control_modes,
        ["disabled", "cbr", "vbr", "0x00000100"]
    );
    assert_eq!(
        (encode.max_quality_levels, encode.max_bitrate),
        (7, 800_000_000)
    );
}

#[test]
fn asks_every_profile_chroma_format_and_bit_depth_once() {
    let mut fake = device(&["VK_KHR_video_decode_h265"], 0x2);
    fake.caps = |_| {
        Ok(Some(CapsAnswer {
            decode_flags: 0x2,
            ..CapsAnswer::default()
        }))
    };
    let report = report(&Fake(vec![fake]));
    let profiles = &report[0].video[0].profiles;
    assert_eq!(profiles.len(), 5 * 4 * 3);
    assert_eq!(profiles[0].profile, "main");
    assert_eq!(profiles[59].profile, "screen-content");
    assert_eq!(profiles[59].chroma, "monochrome");
    assert_eq!(profiles[59].bit_depth, 12);
}

#[test]
fn keeps_going_past_failed_calls() {
    let mut broken = device(&["VK_KHR_video_decode_av1"], 0x4);
    broken.caps = |q| match q.profile {
        0 => Err(Failure::Vulkan(-1)),
        _ => Ok(Some(CapsAnswer::default())),
    };
    broken.formats = Err(Failure::Vulkan(-3));
    let mut lost = device(&[], 0);
    lost.operations = Err(Failure::Vulkan(-4));
    lost.answer.driver = None;
    lost.answer.pci = None;
    let report = report(&Fake(vec![broken, lost]));
    assert_eq!(report[0].problems, ["VK_ERROR_OUT_OF_HOST_MEMORY"]);
    let profiles = &report[0].video[0].profiles;
    assert_eq!(profiles.len(), 2 * 4 * 3);
    assert_eq!(
        profiles[0].picture_formats,
        ["(VK_ERROR_INITIALIZATION_FAILED)"]
    );
    assert_eq!(report[1].problems, ["VK_ERROR_DEVICE_LOST"]);
    assert_eq!(
        (report[1].driver.clone(), report[1].pci_bus.clone()),
        (None, None)
    );
}

#[test]
fn names_numbers_it_doesnt_know() {
    let mut fake = device(&[], u32::MAX);
    fake.answer.vendor_id = 0xabcd;
    fake.answer.kind = -7;
    fake.answer.driver_version = u32::MAX;
    fake.answer.driver.as_mut().unwrap().id = 999;
    let d = &report(&Fake(vec![fake]))[0];
    assert_eq!((d.vendor.as_str(), d.kind.as_str()), ("0xabcd", "other"));
    let driver = d.driver.as_ref().unwrap();
    assert_eq!(driver.id, "driver-999");
    assert_eq!(driver.version, "1023.1023.4095");
    assert_eq!(d.unknown_operations.len(), 32 - 7);
    assert!(
        d.video
            .iter()
            .all(|o| !o.extension && o.profiles.is_empty())
    );
}

#[test]
fn reads_c_strings_and_versions_as_drivers_give_them() {
    let chars = |bytes: &[u8]| -> Vec<std::ffi::c_char> {
        bytes
            .iter()
            .map(|&b| std::ffi::c_char::from_ne_bytes([b]))
            .collect()
    };
    assert_eq!(names::text(&chars(b"radv\0junk")), "radv");
    assert_eq!(names::text(&chars(b"no end")), "no end");
    assert_eq!(names::text(&chars(b"\xff\0")), "\u{fffd}");
    assert_eq!(names::text(&[]), "");
    assert_eq!(
        names::api_version((1 << 29) | (1 << 22) | (3 << 12) | 281),
        "1.3.281"
    );
    let mesa = (25 << 22) | (2 << 12) | 8;
    assert_eq!(names::driver_version(0x1002, mesa), "25.2.8");
    assert_eq!(names::result(-9), "VK_ERROR_INCOMPATIBLE_DRIVER");
    assert_eq!(names::result(-424_242), "VkResult(-424242)");
}

#[test]
fn lists_at_most_32_formats_however_many_the_driver_gives() {
    let mut fake = device(&["VK_KHR_video_decode_h264"], 0x1);
    fake.caps = high_420_8_only;
    fake.formats = Ok(Formats {
        formats: (0..1_000_000).chain(0..1_000_000).collect(),
        cut: false,
    });
    let report = report(&Fake(vec![fake]));
    let formats = &report[0].video[0].profiles[0].picture_formats;
    assert_eq!(formats.len(), 33);
    assert_eq!(formats[0], "VkFormat(0)");
    assert_eq!(formats[31], "VkFormat(31)");
    assert_eq!(formats[32], "(more formats than listed)");
}

#[test]
fn says_when_the_driver_had_more_formats_than_were_read() {
    let mut fake = device(&["VK_KHR_video_decode_h264"], 0x1);
    fake.caps = high_420_8_only;
    fake.formats = Ok(Formats {
        formats: vec![NV12, NV12],
        cut: true,
    });
    let report = report(&Fake(vec![fake]));
    let formats = &report[0].video[0].profiles[0].picture_formats;
    assert_eq!(
        formats,
        &["G8_B8R8_2PLANE_420_UNORM", "(more formats than listed)"]
    );
}

#[test]
fn keeps_a_devices_listing_problems_in_its_report() {
    let mut fake = device(&[], 0);
    fake.problems = vec!["listing extensions: VK_ERROR_OUT_OF_HOST_MEMORY".to_owned()];
    let fine = device(&[], 0);
    let report = report(&Fake(vec![fake, fine]));
    assert_eq!(
        report[0].problems,
        ["listing extensions: VK_ERROR_OUT_OF_HOST_MEMORY"]
    );
    assert_eq!(report[0].name, "GPU");
    assert!(report[1].problems.is_empty());
}
