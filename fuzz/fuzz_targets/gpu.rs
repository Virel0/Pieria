//! A Vulkan driver whose every answer comes from the input: up to 80 devices, extension lists
//! longer than 1,024, device names and driver strings of any bytes, any version, vendor and flag
//! numbers, failed calls and listing problems, profiles accepted or not, and format lists of up
//! to 300 entries with up to 50 distinct formats. Building the report from them never panics;
//! every question it asks is well formed (a listed device, an operation that device offered
//! with its extension listed, a profile, chroma format and bit depth of the codec's own, and
//! formats only for an accepted profile); and every list in the report stays within its cap.

#![no_main]

use std::cell::{Cell, RefCell};

use libfuzzer_sys::fuzz_target;
use pieria_gpu::{
    BIT_DEPTHS, CHROMA, CapsAnswer, Codec, DeviceAnswer, Driver, DriverAnswer, EncodeAnswer,
    Failure, Formats, ProfileQuery, Usage, report,
};

struct Input<'a> {
    bytes: &'a [u8],
    at: Cell<usize>,
    extensions: Vec<Vec<String>>,
    problems: Vec<Vec<String>>,
    /// For each device, the operation bits whose extensions it lists.
    listed: Vec<u32>,
    /// The operations each device answered with, once asked.
    operations: RefCell<Vec<Option<u32>>>,
    /// The last query a device accepted.
    accepted: Cell<Option<(usize, ProfileQuery)>>,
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

    /// Checks a video query is one Vulkan would allow on `device`.
    fn check(&self, device: usize, q: &ProfileQuery) {
        assert!(device < self.extensions.len());
        let offered = self.operations.borrow()[device].expect("operations asked first");
        assert_ne!(
            offered & q.operation.bit(),
            0,
            "an operation the device offers"
        );
        assert_ne!(
            self.listed[device] & q.operation.bit(),
            0,
            "its extension listed"
        );
        assert!(q.operation.profiles().iter().any(|(p, _)| *p == q.profile));
        assert!(CHROMA.iter().any(|(c, _)| *c == q.chroma));
        assert!(BIT_DEPTHS.iter().any(|(b, _)| *b == q.bit_depth));
    }
}

impl Driver for Input<'_> {
    fn device_count(&self) -> usize {
        self.extensions.len()
    }

    fn extensions(&self, device: usize) -> &[String] {
        &self.extensions[device]
    }

    fn problems(&self, device: usize) -> &[String] {
        &self.problems[device]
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

    fn video_operations(&self, device: usize) -> Result<u32, Failure> {
        let answer = self.failure().map_or_else(|| Ok(self.u32()), Err);
        self.operations.borrow_mut()[device] = Some(*answer.as_ref().unwrap_or(&0));
        answer
    }

    fn video_capabilities(
        &self,
        device: usize,
        q: &ProfileQuery,
    ) -> Result<Option<CapsAnswer>, Failure> {
        self.check(device, q);
        if let Some(e) = self.failure() {
            return Err(e);
        }
        let accepted = self.byte() % 4 == 0;
        if accepted {
            self.accepted.set(Some((device, *q)));
        }
        Ok(accepted.then(|| CapsAnswer {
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

    fn video_formats(&self, device: usize, q: &ProfileQuery, _: Usage) -> Result<Formats, Failure> {
        self.check(device, q);
        assert_eq!(
            self.accepted.get(),
            Some((device, *q)),
            "formats of an accepted profile"
        );
        if let Some(e) = self.failure() {
            return Err(e);
        }
        let count = match self.byte() {
            250.. => 300,
            n => usize::from(n % 8),
        };
        let first = self.u32() as i32;
        Ok(Formats {
            formats: (0..count)
                .map(|i| first.wrapping_add(i as i32 % 50))
                .collect(),
            cut: self.byte() % 8 == 0,
        })
    }
}

fuzz_target!(|bytes: &[u8]| {
    let [devices, rest @ ..] = bytes else {
        return;
    };
    // Most inputs have a few devices; a few have up to 80, past the 64 the loader side reads.
    let count = match devices {
        240.. => usize::from(devices - 175),
        n => usize::from(n % 4),
    };
    // Each device lists a choice of the codec extensions, from its byte's bits, after a run of
    // other names as long as the byte says, and maybe a listing problem.
    let byte = |i: usize| rest.get(i % rest.len().max(1)).copied().unwrap_or(0);
    let extensions = (0..count)
        .map(|d| {
            let mask = byte(d);
            let others = (0..usize::from(byte(d + 1)) * 5).map(|i| format!("VK_X_{i}"));
            others
                .chain(
                    Codec::ALL
                        .iter()
                        .enumerate()
                        .filter(|(i, _)| mask & (1 << i) != 0)
                        .map(|(_, c)| c.extension().to_owned()),
                )
                .collect()
        })
        .collect::<Vec<Vec<String>>>();
    let problems = (0..count)
        .map(|d| match byte(d + 2) % 4 {
            0 => vec!["listing extensions: VK_ERROR_OUT_OF_HOST_MEMORY".to_owned()],
            _ => Vec::new(),
        })
        .collect();
    let listed = (0..count)
        .map(|d| {
            let mask = byte(d);
            (0..Codec::ALL.len())
                .filter(|i| mask & (1 << i) != 0)
                .fold(0, |all, i| all | Codec::ALL[i].bit())
        })
        .collect();
    let input = Input {
        bytes: rest,
        listed,
        at: Cell::new(count),
        extensions,
        problems,
        operations: RefCell::new(vec![None; count]),
        accepted: Cell::new(None),
    };
    let report = report(&input);
    assert_eq!(report.len(), count);
    for (d, device) in report.iter().enumerate() {
        assert!(device.problems.starts_with(&input.problems[d]));
        assert!(device.video.len() <= Codec::ALL.len());
        assert!(device.unknown_operations.len() <= 32 - Codec::ALL.len());
        for operation in &device.video {
            assert!(operation.extension || operation.profiles.is_empty());
            assert!(operation.profiles.len() <= 5 * 4 * 3);
            for profile in &operation.profiles {
                assert!(!profile.profile.is_empty() && !profile.chroma.is_empty());
                assert!(matches!(profile.bit_depth, 8 | 10 | 12));
                assert!(profile.picture_formats.len() <= 33 && profile.dpb_formats.len() <= 33);
            }
        }
    }
});
