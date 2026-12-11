use pieria_gpu::{Capabilities, Device, DriverInfo, Encode, Operation, Profile, SCHEMA};

use super::*;

fn encoder() -> Device {
    Device {
        name: "GPU".to_owned(),
        vendor: "nvidia".to_owned(),
        vendor_id: 4318,
        device_id: 1,
        kind: "discrete".to_owned(),
        api_version: "1.4.312".to_owned(),
        driver: Some(DriverInfo {
            id: "nvidia-proprietary".to_owned(),
            name: "NVIDIA".to_owned(),
            info: "580.196.07".to_owned(),
            version: "580.196.07".to_owned(),
        }),
        pci_bus: None,
        video: vec![Operation {
            operation: "encode-h264".to_owned(),
            extension: true,
            profiles: vec![Profile {
                profile: "high".to_owned(),
                chroma: "4:2:0".to_owned(),
                bit_depth: 8,
                min_coded_extent: [48, 16],
                max_coded_extent: [4096, 4096],
                max_dpb_slots: 17,
                max_active_references: 16,
                dpb_and_output: vec![],
                picture_formats: vec!["G8_B8R8_2PLANE_420_UNORM".to_owned()],
                dpb_formats: vec!["G8_B8R8_2PLANE_420_UNORM".to_owned()],
                encode: Some(Encode {
                    rate_control_modes: vec!["cbr".to_owned(), "vbr".to_owned()],
                    max_quality_levels: 7,
                    max_bitrate: 800_000_000,
                }),
            }],
        }],
        unknown_operations: vec![],
        problems: vec![],
    }
}

#[test]
fn prints_the_report_in_its_documented_shape() {
    let report = Capabilities {
        schema: SCHEMA,
        vulkan: Status::Available,
        detail: None,
        loader_version: Some("1.4.321".to_owned()),
        devices: vec![encoder()],
    };
    let json = serde_json::to_string(&report).unwrap();
    let expected = concat!(
        r#"{"schema":1,"vulkan":"available","detail":null,"loader_version":"1.4.321","#,
        r#""devices":[{"name":"GPU","vendor":"nvidia","vendor_id":4318,"device_id":1,"#,
        r#""kind":"discrete","api_version":"1.4.312","driver":{"id":"nvidia-proprietary","#,
        r#""name":"NVIDIA","info":"580.196.07","version":"580.196.07"},"pci_bus":null,"#,
        r#""video":[{"operation":"encode-h264","extension":true,"profiles":[{"#,
        r#""profile":"high","chroma":"4:2:0","bit_depth":8,"min_coded_extent":[48,16],"#,
        r#""max_coded_extent":[4096,4096],"max_dpb_slots":17,"max_active_references":16,"#,
        r#""dpb_and_output":[],"picture_formats":["G8_B8R8_2PLANE_420_UNORM"],"#,
        r#""dpb_formats":["G8_B8R8_2PLANE_420_UNORM"],"encode":{"#,
        r#""rate_control_modes":["cbr","vbr"],"max_quality_levels":7,"#,
        r#""max_bitrate":800000000}}]}],"unknown_operations":[],"problems":[]}]}"#,
    );
    assert_eq!(json, expected);
    let back: Capabilities = serde_json::from_str(&json).unwrap();
    assert_eq!(back, report);
}

#[test]
fn names_each_status_in_kebab_case() {
    let names: Vec<String> = [
        Status::Available,
        Status::NoLibrary,
        Status::LoaderTooOld,
        Status::NoDriver,
        Status::NoDevices,
        Status::Failed,
    ]
    .iter()
    .map(|s| serde_json::to_string(s).unwrap())
    .collect();
    assert_eq!(
        names,
        [
            r#""available""#,
            r#""no-library""#,
            r#""loader-too-old""#,
            r#""no-driver""#,
            r#""no-devices""#,
            r#""failed""#
        ]
    );
}

#[test]
fn exits_with_a_status_that_says_whether_there_is_a_gpu() {
    assert_eq!(outcome(Status::Available), None);
    for status in [
        Status::NoLibrary,
        Status::LoaderTooOld,
        Status::NoDriver,
        Status::NoDevices,
    ] {
        assert_eq!(outcome(status).map(|(code, _)| code), Some(4));
    }
    assert_eq!(outcome(Status::Failed).map(|(code, _)| code), Some(5));
}

#[test]
fn prints_vaapi_beside_the_vulkan_report() {
    let vulkan = Capabilities {
        schema: SCHEMA,
        vulkan: Status::NoLibrary,
        detail: None,
        loader_version: None,
        devices: vec![],
    };
    let vaapi = pieria_vaapi::Capabilities {
        status: pieria_vaapi::Status::Available,
        detail: None,
        devices: vec![pieria_vaapi::Device {
            node: "renderD128".to_owned(),
            pci_bus: Some("0000:00:02.0".to_owned()),
            status: pieria_vaapi::DeviceStatus::Available,
            detail: None,
            api_version: Some("1.20".to_owned()),
            vendor: Some("driver".to_owned()),
            profiles: vec![pieria_vaapi::Profile {
                profile: "hevc-main-10".to_owned(),
                entrypoints: vec!["decode".to_owned()],
                decode: Some(pieria_vaapi::Decode {
                    formats: vec!["4:2:0 10-bit".to_owned()],
                    max_width: Some(8192),
                    max_height: Some(4352),
                }),
            }],
            problems: vec![],
        }],
    };
    let json = serde_json::to_string(&Report {
        vulkan: &vulkan,
        vaapi: &vaapi,
    })
    .unwrap();
    let expected = concat!(
        r#"{"schema":1,"vulkan":"no-library","detail":null,"loader_version":null,"devices":[],"#,
        r#""vaapi":{"status":"available","detail":null,"devices":[{"node":"renderD128","#,
        r#""pci_bus":"0000:00:02.0","status":"available","detail":null,"api_version":"1.20","#,
        r#""vendor":"driver","profiles":[{"profile":"hevc-main-10","entrypoints":["decode"],"#,
        r#""decode":{"formats":["4:2:0 10-bit"],"max_width":8192,"max_height":4352}}],"#,
        r#""problems":[]}]}}"#,
    );
    assert_eq!(json, expected);
}
