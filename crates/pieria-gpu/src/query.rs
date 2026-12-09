//! Turning a driver's answers into the report.

use crate::driver::{BIT_DEPTHS, CHROMA, CapsAnswer, Codec, Driver, Formats, ProfileQuery, Usage};
use crate::names;
use crate::report::{Device, DriverInfo, Encode, Operation, Profile};

/// Describes every device `driver` lists, asking only what the device's answers make valid to
/// ask.
pub fn report(driver: &impl Driver) -> Vec<Device> {
    (0..driver.device_count())
        .map(|device| describe(driver, device))
        .collect()
}

fn describe(driver: &impl Driver, device: usize) -> Device {
    let answer = driver.properties(device);
    let mut report = Device {
        name: answer.name,
        vendor: names::vendor(answer.vendor_id),
        vendor_id: answer.vendor_id,
        device_id: answer.device_id,
        kind: names::device_kind(answer.kind),
        api_version: names::api_version(answer.api_version),
        driver: answer.driver.map(|d| DriverInfo {
            id: names::driver_id(d.id),
            name: d.name,
            info: d.info,
            version: names::driver_version(answer.vendor_id, answer.driver_version),
        }),
        pci_bus: answer.pci.map(|[domain, bus, dev, function]| {
            format!("{domain:04x}:{bus:02x}:{dev:02x}.{function:x}")
        }),
        video: Vec::new(),
        unknown_operations: Vec::new(),
        problems: driver.problems(device).to_vec(),
    };
    video(driver, device, &mut report);
    report
}

/// Fills in the device's video operations.
fn video(driver: &impl Driver, device: usize, report: &mut Device) {
    let operations = match driver.video_operations(device) {
        Ok(operations) => operations,
        Err(e) => {
            report.problems.push(e.to_string());
            0
        }
    };
    let known = Codec::ALL.iter().fold(0, |all, codec| all | codec.bit());
    report.unknown_operations = names::flags(operations & !known, &[]);
    for codec in Codec::ALL.into_iter().filter(|c| operations & c.bit() != 0) {
        let extension = driver
            .extensions(device)
            .iter()
            .any(|name| name == codec.extension());
        let mut profiles = Vec::new();
        if extension {
            for query in queries(codec) {
                match driver.video_capabilities(device, &query) {
                    Ok(Some(caps)) => profiles.push(profile(driver, device, &query, &caps)),
                    Ok(None) => {}
                    Err(e) => push_once(&mut report.problems, e.to_string()),
                }
            }
        }
        report.video.push(Operation {
            operation: codec.name().to_owned(),
            extension,
            profiles,
        });
    }
}

/// Every profile, chroma format and bit depth of `codec` Pieria asks about.
fn queries(codec: Codec) -> impl Iterator<Item = ProfileQuery> {
    codec.profiles().iter().flat_map(move |&(profile, _)| {
        CHROMA.into_iter().flat_map(move |(chroma, _)| {
            BIT_DEPTHS
                .into_iter()
                .map(move |(bit_depth, _)| ProfileQuery {
                    operation: codec,
                    profile,
                    chroma,
                    bit_depth,
                })
        })
    })
}

/// The report of a profile the device accepts, with the formats it offers for it.
fn profile(
    driver: &impl Driver,
    device: usize,
    query: &ProfileQuery,
    caps: &CapsAnswer,
) -> Profile {
    let codec = query.operation;
    let formats = |usage| match driver.video_formats(device, query, usage) {
        Ok(listed) => unique_names(&listed),
        Err(e) => vec![format!("({e})")],
    };
    let name = |table: &[(u32, &str)], value| {
        table
            .iter()
            .find(|(v, _)| *v == value)
            .map_or_else(String::new, |(_, name)| (*name).to_owned())
    };
    Profile {
        profile: name(codec.profiles(), query.profile),
        chroma: name(&CHROMA, query.chroma),
        bit_depth: BIT_DEPTHS
            .iter()
            .find(|(flag, _)| *flag == query.bit_depth)
            .map_or(0, |(_, bits)| *bits),
        picture_formats: formats(Usage::Picture),
        dpb_formats: formats(Usage::Dpb),
        ..profile_caps(codec, caps)
    }
}

/// The parts of a profile's report that come from its capabilities.
fn profile_caps(codec: Codec, caps: &CapsAnswer) -> Profile {
    Profile {
        profile: String::new(),
        chroma: String::new(),
        bit_depth: 0,
        min_coded_extent: caps.min_extent,
        max_coded_extent: caps.max_extent,
        max_dpb_slots: caps.max_dpb_slots,
        max_active_references: caps.max_active_references,
        dpb_and_output: if codec.encodes() {
            Vec::new()
        } else {
            names::flags(caps.decode_flags, &names::DECODE_FLAGS)
        },
        picture_formats: Vec::new(),
        dpb_formats: Vec::new(),
        encode: caps
            .encode
            .as_ref()
            .filter(|_| codec.encodes())
            .map(|e| Encode {
                rate_control_modes: names::flags(e.rate_control_modes, &names::RATE_CONTROL),
                max_quality_levels: e.max_quality_levels,
                max_bitrate: e.max_bitrate,
            }),
    }
}

/// The most distinct formats listed per profile and usage; drivers offer one to three.
const MAX_FORMAT_NAMES: usize = 32;

/// The last entry of a format list that was cut short.
const CUT: &str = "(more formats than listed)";

/// Format names in the driver's order, each once (drivers list a format again for each tiling
/// or set of image flags it allows), at most [`MAX_FORMAT_NAMES`] of them.
fn unique_names(listed: &Formats) -> Vec<String> {
    // At most MAX_FORMAT_NAMES are kept, so each look-up is short however long the list.
    let mut seen: Vec<i32> = Vec::new();
    for &format in &listed.formats {
        if seen.contains(&format) {
            continue;
        }
        if seen.len() == MAX_FORMAT_NAMES {
            return named(&seen, true);
        }
        seen.push(format);
    }
    named(&seen, listed.cut)
}

fn named(formats: &[i32], cut: bool) -> Vec<String> {
    let names = formats.iter().map(|&f| names::format(f));
    names.chain(cut.then(|| CUT.to_owned())).collect()
}

fn push_once(problems: &mut Vec<String>, problem: String) {
    if !problems.contains(&problem) {
        problems.push(problem);
    }
}

#[cfg(test)]
mod tests;
