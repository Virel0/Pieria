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
