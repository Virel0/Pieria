//! A libva whose every answer comes from the input: up to 80 render nodes, drivers that start or
//! fail with any status, vendor strings of any bytes and length, profile and entrypoint lists of
//! any values and up to 2,000 entries, duplicates included, and attributes of any values or the
//! wrong count. Building the report from them never panics; every question it asks names a
//! device that exists and, for attributes, a profile and entrypoint that device listed; and every
//! list and string in the report stays within its cap.

#![no_main]

use std::cell::{Cell, RefCell};

use libfuzzer_sys::fuzz_target;
use pieria_vaapi::{
    Driver, Failure, InitAnswer, MAX_ENTRYPOINTS, MAX_PROFILES, MAX_VENDOR, NodeAnswer, report,
};

/// The entrypoints a device answered, for each profile asked about.
type Answered = Vec<(i32, Vec<i32>)>;

struct Input<'a> {
    bytes: &'a [u8],
    at: Cell<usize>,
    devices: usize,
    /// Each device's profile list, once asked.
    listed: RefCell<Vec<Option<Vec<i32>>>>,
    /// The entrypoints each device answered for each profile.
    entrypoints: RefCell<Vec<Answered>>,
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

    fn i32(&self) -> i32 {
        i32::from_le_bytes([self.byte(), self.byte(), self.byte(), self.byte()])
    }

    fn failure(&self) -> Option<Failure> {
        (self.byte() % 16 == 0).then(|| Failure::Va(i32::from(self.byte())))
    }

    fn list(&self, small: bool) -> Vec<i32> {
        let length = match self.byte() % 8 {
            0 => usize::from(self.byte()) * 8,
            _ => usize::from(self.byte() % 24),
        };
        (0..length)
            .map(|_| {
                if small {
                    i32::from(self.byte() % 48) - 1
                } else {
                    self.i32()
                }
            })
            .collect()
    }
}

impl Driver for Input<'_> {
    fn device_count(&self) -> usize {
        self.devices
    }

    fn node(&self, device: usize) -> NodeAnswer {
        assert!(device < self.devices);
        NodeAnswer {
            name: format!("renderD{}", 128 + device),
            pci_bus: (self.byte() % 2 == 0).then(|| "0000:00:02.0".to_owned()),
        }
    }

    fn initialized(&self, device: usize) -> Result<InitAnswer, Failure> {
        assert!(device < self.devices);
        if let Some(e) = self.failure() {
            return Err(e);
        }
        let length = usize::from(self.byte()) * 4;
        let vendor: Vec<u8> = (0..length).map(|_| self.byte()).collect();
        Ok(InitAnswer {
            version: (self.i32(), self.i32()),
            vendor: (self.byte() % 4 != 0).then(|| String::from_utf8_lossy(&vendor).into_owned()),
        })
    }

    fn profiles(&self, device: usize) -> Result<Vec<i32>, Failure> {
        assert!(device < self.devices);
        if let Some(e) = self.failure() {
            return Err(e);
        }
        let list = self.list(self.byte() % 2 == 0);
        self.listed.borrow_mut()[device] = Some(list.clone());
        Ok(list)
    }

    fn entrypoints(&self, device: usize, profile: i32) -> Result<Vec<i32>, Failure> {
        let listed = self.listed.borrow();
        let profiles = listed[device].as_ref().expect("profiles asked first");
        assert!(profiles.contains(&profile));
        if let Some(e) = self.failure() {
            return Err(e);
        }
        let list = self.list(true);
        self.entrypoints.borrow_mut()[device].push((profile, list.clone()));
        Ok(list)
    }

    fn attributes(
        &self,
        device: usize,
        profile: i32,
        entrypoint: i32,
        types: &[i32],
    ) -> Result<Vec<u32>, Failure> {
        let answered = self.entrypoints.borrow();
        assert!(
            answered[device]
                .iter()
                .any(|(p, list)| *p == profile && list.contains(&entrypoint))
        );
        if let Some(e) = self.failure() {
            return Err(e);
        }
        let count = if self.byte() % 8 == 0 {
            usize::from(self.byte() % 6)
        } else {
            types.len()
        };
        Ok((0..count).map(|_| self.i32() as u32).collect())
    }
}

fuzz_target!(|data: &[u8]| {
    let devices = usize::from(data.first().copied().unwrap_or(0) % 81);
    let input = Input {
        bytes: data,
        at: Cell::new(1),
        devices,
        listed: RefCell::new(vec![None; devices]),
        entrypoints: RefCell::new(vec![Vec::new(); devices]),
    };
    let devices = report(&input);
    assert_eq!(devices.len(), input.devices);
    for d in &devices {
        assert!(d.profiles.len() <= MAX_PROFILES);
        assert!(
            d.vendor
                .as_ref()
                .is_none_or(|v| v.chars().count() <= MAX_VENDOR)
        );
        for p in &d.profiles {
            assert!(p.entrypoints.len() <= MAX_ENTRYPOINTS);
            assert!(p.decode.as_ref().is_none_or(|x| x.formats.len() <= 11));
        }
    }
});
