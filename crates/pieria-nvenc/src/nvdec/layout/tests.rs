use super::*;
use crate::nvdec::test_streams::{gpu_jobs, jobs};

/// A device decoding 16x16 to 8192x8192.
const DEVICE: DeviceSizes = DeviceSizes {
    smallest: [16, 16],
    largest: [8192, 8192],
    macroblocks: 262_144,
};

#[test]
fn every_frame_of_one_format_and_size_is_laid_out() {
    for name in [
        "av1-access-256x144",
        "av1-superres-256x144",
        "av1-tiles-512x256",
    ] {
        let all = gpu_jobs(name);
        let layout = Av1Layout::new(&all[0], DEVICE, &Limits::default()).unwrap();
        for job in &all {
            layout.check(job).unwrap();
        }
    }
}

#[test]
fn a_change_of_bit_depth_at_the_same_size_is_refused() {
    let eight = &gpu_jobs("av1-access-256x144")[0];
    let ten = &gpu_jobs("av1-grain10-256x144")[0];
    assert_eq!(eight.setup.size, ten.setup.size);
    let layout = Av1Layout::new(eight, DEVICE, &Limits::default()).unwrap();
    assert!(matches!(
        layout.check(ten),
        Err(Error::Decode(DecodeError::Unsupported(_)))
    ));
    let mut other = eight.clone();
    other.format.profile_idc = 1;
    assert!(layout.check(&other).is_err());
}

#[test]
fn a_change_of_size_is_refused() {
    let small = &gpu_jobs("av1-access-256x144")[0];
    let large = &gpu_jobs("av1-tiles-512x256")[0];
    let layout = Av1Layout::new(small, DEVICE, &Limits::default()).unwrap();
    assert!(layout.check(large).is_err());
}

#[test]
fn a_stream_outside_the_devices_sizes_is_refused_before_a_decoder_is_made() {
    let job = &gpu_jobs("av1-access-256x144")[0];
    let unsupported = |device| {
        matches!(
            Av1Layout::new(job, device, &Limits::default()),
            Err(Error::Decode(DecodeError::Unsupported(_)))
        )
    };
    assert!(unsupported(DeviceSizes {
        smallest: [257, 16],
        ..DEVICE
    }));
    assert!(unsupported(DeviceSizes {
        smallest: [16, 145],
        ..DEVICE
    }));
    assert!(unsupported(DeviceSizes {
        largest: [254, 8192],
        ..DEVICE
    }));
    assert!(unsupported(DeviceSizes {
        macroblocks: 16 * 8,
        ..DEVICE
    }));
    assert!(!unsupported(DeviceSizes {
        smallest: [256, 144],
        largest: [256, 144],
        macroblocks: 16 * 9,
    }));
}

#[test]
fn odd_sizes_get_surfaces_rounded_up_to_even() {
    for (name, size) in [("255x143", [255, 143]), ("1279x719", [1279, 719])] {
        let all = jobs(&format!("tests/files/av1-odd-{name}"));
        let layout = Av1Layout::new(&all[0], DEVICE, &Limits::default()).unwrap();
        assert_eq!(layout.size(), size);
        assert_eq!(layout.surface(), size.map(|s| s + 1));
        assert_eq!(all[0].header.size.upscaled_width, size[0]);
        for job in &all {
            layout.check(job).unwrap();
        }
    }
}
