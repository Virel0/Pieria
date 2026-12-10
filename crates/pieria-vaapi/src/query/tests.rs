use super::*;
use crate::driver::{InitAnswer, NodeAnswer};
use crate::ffi::{ATTRIB_NOT_SUPPORTED, profile, rt_format};

/// A driver with made-up answers: one node that starts, one that has no driver.
struct Fake {
    profiles: Vec<i32>,
    entrypoints: Vec<i32>,
    attributes: Result<Vec<u32>, Failure>,
}

impl Driver for Fake {
    fn device_count(&self) -> usize {
        2
    }

    fn node(&self, device: usize) -> NodeAnswer {
        NodeAnswer {
            name: format!("renderD{}", 128 + device),
            pci_bus: (device == 0).then(|| "0000:0f:00.0".to_owned()),
        }
    }

    fn initialized(&self, device: usize) -> Result<InitAnswer, Failure> {
        match device {
            0 => Ok(InitAnswer {
                version: (1, 20),
                vendor: Some("x".repeat(1_000)),
            }),
            _ => Err(Failure::Va(-1)),
        }
    }

    fn profiles(&self, _: usize) -> Result<Vec<i32>, Failure> {
        Ok(self.profiles.clone())
    }

    fn entrypoints(&self, _: usize, _: i32) -> Result<Vec<i32>, Failure> {
        Ok(self.entrypoints.clone())
    }

    fn attributes(&self, _: usize, _: i32, _: i32, _: &[i32]) -> Result<Vec<u32>, Failure> {
        self.attributes.clone()
    }
}

fn fake() -> Fake {
    Fake {
        profiles: vec![
            profile::H264_HIGH,
            profile::HEVC_MAIN_10,
            profile::H264_HIGH,
        ],
        entrypoints: vec![1, 6, 1],
        attributes: Ok(vec![
            rt_format::YUV420 | rt_format::YUV420_10,
            4096,
            ATTRIB_NOT_SUPPORTED,
        ]),
    }
}

#[test]
fn describes_each_profile_once_with_what_it_decodes() {
    let devices = report(&fake());
    assert_eq!(devices.len(), 2);
    let d = &devices[0];
    assert_eq!(d.node, "renderD128");
    assert_eq!(d.pci_bus.as_deref(), Some("0000:0f:00.0"));
    assert_eq!(d.status, DeviceStatus::Available);
    assert_eq!(d.api_version.as_deref(), Some("1.20"));
    assert_eq!(d.vendor.as_ref().map(String::len), Some(MAX_VENDOR));
    let names: Vec<&str> = d.profiles.iter().map(|p| p.profile.as_str()).collect();
    assert_eq!(names, ["h264-high", "hevc-main-10"]);
    let high = &d.profiles[0];
    assert_eq!(high.entrypoints, ["decode", "encode"]);
    let decode = high.decode.as_ref().unwrap();
    assert_eq!(decode.formats, ["4:2:0", "4:2:0 10-bit"]);
    assert_eq!(decode.max_width, Some(4096));
    assert_eq!(decode.max_height, None);
    assert!(d.problems.is_empty());
}

#[test]
fn says_why_a_node_has_no_driver() {
    let devices = report(&fake());
    let d = &devices[1];
    assert_eq!(d.status, DeviceStatus::NoDriver);
    assert_eq!(d.detail.as_deref(), Some("VA_STATUS_ERROR_UNKNOWN"));
    assert!(d.profiles.is_empty() && d.api_version.is_none());
}

#[test]
fn caps_lists_and_keeps_failed_answers_as_problems() {
    let driver = Fake {
        profiles: (0..1_000).collect(),
        entrypoints: (0..100).collect(),
        attributes: Err(Failure::Va(0x12)),
    };
    let devices = report(&driver);
    let d = &devices[0];
    assert_eq!(d.profiles.len(), MAX_PROFILES);
    assert!(
        d.profiles
            .iter()
            .all(|p| p.entrypoints.len() == MAX_ENTRYPOINTS)
    );
    assert!(d.problems.contains(&"more profiles than listed".to_owned()));
    assert!(
        d.problems
            .contains(&"mpeg2-simple: attributes: VA_STATUS_ERROR_INVALID_PARAMETER".to_owned())
    );
    let decode = d.profiles[0].decode.as_ref().unwrap();
    assert!(decode.formats.is_empty() && decode.max_width.is_none());
}

#[test]
fn refuses_attributes_answered_out_of_shape() {
    let driver = Fake {
        attributes: Ok(vec![1]),
        ..fake()
    };
    let devices = report(&driver);
    let decode = devices[0].profiles[0].decode.as_ref().unwrap();
    assert!(decode.formats.is_empty());
    assert!(devices[0].problems[0].ends_with("attributes answered out of shape"));
}
