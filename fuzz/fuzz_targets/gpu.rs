//! A Vulkan driver whose every answer comes from the input: device names and driver strings of
//! any bytes, any version, vendor and flag numbers, failed calls, and profiles accepted or not.
//! Building the report from them never panics, asks about an operation's profiles only where its
//! extension is listed, and keeps every list within what was asked.

#![no_main]

use std::cell::Cell;

use libfuzzer_sys::fuzz_target;
use pieria_gpu::{
    CapsAnswer, Codec, DeviceAnswer, Driver, DriverAnswer, EncodeAnswer, Failure, ProfileQuery,
    Usage, report,
};

struct Input<'a> {
    bytes: &'a [u8],
    at: Cell<usize>,
    extensions: Vec<Vec<String>>,
}

impl Input<'_> {
    fn byte(&self) -> u8 {
        let at = self.at.get();
        self.at.set(at.wrapping_add(1));
        if self.bytes.is_empty() {
            return 0;
        }
        self.bytes[at % self.bytes.len()]
    }

    fn u32(&self) -> u32 {
        u32::from_le_bytes([self.byte(), self.byte(), self.byte(), self.byte()])
    }

    fn text(&self) -> String {
        let length = usize::from(self.byte() % 40);
        let bytes: Vec<u8> = (0..length).map(|_| self.byte()).collect();
        String::from_utf8_lossy(&bytes).into_owned()
    }

    fn failure(&self) -> Option<Failure> {
        (self.byte() % 16 == 0).then(|| Failure::Vulkan(-(i32::from(self.byte()))))
    }
}

impl Driver for Input<'_> {
    fn device_count(&self) -> usize {
        self.extensions.len()
    }

    fn extensions(&self, device: usize) -> &[String] {
        self.extensions.get(device).map_or(&[], Vec::as_slice)
    }

    fn properties(&self, _: usize) -> DeviceAnswer {
        DeviceAnswer {
            name: self.text(),
            vendor_id: self.u32(),
            device_id: self.u32(),
            kind: self.u32() as i32,
            api_version: self.u32(),
            driver_version: self.u32(),
            driver: (self.byte() % 2 == 0).then(|| DriverAnswer {
                id: self.u32() as i32,
                name: self.text(),
                info: self.text(),
            }),
            pci: (self.byte() % 2 == 0).then(|| [self.u32(), self.u32(), self.u32(), self.u32()]),
        }
    }

    fn video_operations(&self, _: usize) -> Result<u32, Failure> {
        self.failure().map_or_else(|| Ok(self.u32()), Err)
    }

    fn video_capabilities(
        &self,
        _: usize,
        _: &ProfileQuery,
    ) -> Result<Option<CapsAnswer>, Failure> {
        if let Some(e) = self.failure() {
            return Err(e);
        }
        Ok((self.byte() % 4 == 0).then(|| CapsAnswer {
            min_extent: [self.u32(), self.u32()],
            max_extent: [self.u32(), self.u32()],
            max_dpb_slots: self.u32(),
            max_active_references: self.u32(),
            decode_flags: self.u32(),
            encode: (self.byte() % 2 == 0).then(|| EncodeAnswer {
                rate_control_modes: self.u32(),
                max_quality_levels: self.u32(),
                max_bitrate: u64::from(self.u32()) << 16,
            }),
        }))
    }

    fn video_formats(&self, _: usize, _: &ProfileQuery, _: Usage) -> Result<Vec<i32>, Failure> {
        if let Some(e) = self.failure() {
            return Err(e);
        }
        let count = self.byte() % 8;
        Ok((0..count).map(|_| self.u32() as i32).collect())
    }
}

fuzz_target!(|bytes: &[u8]| {
    let [devices, rest @ ..] = bytes else {
        return;
    };
    // Each device lists a choice of the codec extensions, from the next byte's bits.
    let extensions = rest
        .iter()
        .take(usize::from(devices % 4))
        .map(|&mask| {
            Codec::ALL
                .iter()
                .enumerate()
                .filter(|(i, _)| mask & (1 << i) != 0)
                .map(|(_, c)| c.extension().to_owned())
                .collect()
        })
        .collect::<Vec<Vec<String>>>();
    let input = Input {
        bytes: rest,
        at: Cell::new(extensions.len()),
        extensions,
    };
    let report = report(&input);
    assert_eq!(report.len(), input.extensions.len());
    for device in &report {
        assert!(device.video.len() <= Codec::ALL.len());
        assert!(device.unknown_operations.len() <= 32 - Codec::ALL.len());
        for operation in &device.video {
            assert!(operation.extension || operation.profiles.is_empty());
            assert!(operation.profiles.len() <= 5 * 4 * 3);
            for profile in &operation.profiles {
                assert!(!profile.profile.is_empty() && !profile.chroma.is_empty());
                assert!(matches!(profile.bit_depth, 8 | 10 | 12));
                assert!(profile.picture_formats.len() <= 8 && profile.dpb_formats.len() <= 8);
            }
        }
    }
});
