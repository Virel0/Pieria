//! Turning a [`Driver`]'s answers into the report's devices.

use crate::driver::{Driver, Failure};
use crate::ffi::{ATTRIB_NOT_SUPPORTED, attrib, entrypoint};
use crate::names;
use crate::report::{Decode, Device, DeviceStatus, Profile};

/// The most profiles reported for one device; libva 2.24 names 42.
pub const MAX_PROFILES: usize = 128;
/// The most entrypoints reported for one profile; libva 2.24 names 13.
pub const MAX_ENTRYPOINTS: usize = 32;
/// The most characters of a driver's description kept.
pub const MAX_VENDOR: usize = 256;

/// Describes every device `driver` answers for, in its order.
pub fn report(driver: &dyn Driver) -> Vec<Device> {
    (0..driver.device_count())
        .map(|device| describe(driver, device))
        .collect()
}

fn describe(driver: &dyn Driver, device: usize) -> Device {
    let node = driver.node(device);
    let mut report = Device {
        node: node.name,
        pci_bus: node.pci_bus,
        status: DeviceStatus::Available,
        detail: None,
        api_version: None,
        vendor: None,
        profiles: Vec::new(),
        problems: Vec::new(),
    };
    let init = match driver.initialized(device) {
        Ok(init) => init,
        Err(e) => {
            report.status = match e {
                Failure::Open(_) => DeviceStatus::Unopened,
                _ => DeviceStatus::NoDriver,
            };
            report.detail = Some(e.to_string());
            return report;
        }
    };
    report.api_version = Some(format!("{}.{}", init.version.0, init.version.1));
    report.vendor = init
        .vendor
        .map(|v| v.chars().take(MAX_VENDOR).collect::<String>());
    let profiles = match driver.profiles(device) {
        Ok(profiles) => profiles,
        Err(e) => {
            report.problems.push(format!("profiles: {e}"));
            return report;
        }
    };
    let mut seen = Vec::new();
    for profile in profiles {
        if seen.contains(&profile) {
            continue;
        }
        if seen.len() == MAX_PROFILES {
            report.problems.push("more profiles than listed".to_owned());
            break;
        }
        seen.push(profile);
        report.profiles.push(describe_profile(
            driver,
            device,
            profile,
            &mut report.problems,
        ));
    }
    report
}

fn describe_profile(
    driver: &dyn Driver,
    device: usize,
    profile: i32,
    problems: &mut Vec<String>,
) -> Profile {
    let name = names::profile(profile);
    let answered = match driver.entrypoints(device, profile) {
        Ok(list) => list,
        Err(e) => {
            problems.push(format!("{name}: entrypoints: {e}"));
            Vec::new()
        }
    };
    let mut entrypoints = Vec::new();
    for e in answered {
        if entrypoints.contains(&e) {
            continue;
        }
        if entrypoints.len() == MAX_ENTRYPOINTS {
            problems.push(format!("{name}: more entrypoints than listed"));
            break;
        }
        entrypoints.push(e);
    }
    let decode = entrypoints
        .contains(&entrypoint::VLD)
        .then(|| decode_limits(driver, device, profile, &name, problems));
    Profile {
        entrypoints: entrypoints.into_iter().map(names::entrypoint).collect(),
        profile: name,
        decode,
    }
}

/// What the driver says it decodes for `profile`: its picture formats and largest size.
fn decode_limits(
    driver: &dyn Driver,
    device: usize,
    profile: i32,
    name: &str,
    problems: &mut Vec<String>,
) -> Decode {
    let types = [
        attrib::RT_FORMAT,
        attrib::MAX_PICTURE_WIDTH,
        attrib::MAX_PICTURE_HEIGHT,
    ];
    let values = match driver.attributes(device, profile, entrypoint::VLD, &types) {
        Ok(values) if values.len() == types.len() => values,
        Ok(_) => {
            problems.push(format!("{name}: attributes answered out of shape"));
            Vec::new()
        }
        Err(e) => {
            problems.push(format!("{name}: attributes: {e}"));
            Vec::new()
        }
    };
    let value = |i: usize| {
        values
            .get(i)
            .copied()
            .filter(|&v| v != ATTRIB_NOT_SUPPORTED)
    };
    Decode {
        formats: value(0).map(names::rt_formats).unwrap_or_default(),
        max_width: value(1).filter(|&v| v > 0),
        max_height: value(2).filter(|&v| v > 0),
    }
}

#[cfg(test)]
mod tests;
