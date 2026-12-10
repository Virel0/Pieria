//! Opening a decoding session on the render node that decodes a stream's format.

use pieria_core::Limits;
use pieria_gpu::decode::Format;

use crate::Vaapi;
use crate::error::{DecodeError, unsupported};
use crate::ffi::{ATTRIB_NOT_SUPPORTED, FOURCC_NV12, FOURCC_P010, attrib, entrypoint, rt_format};
use crate::names;
use crate::sys::{Display, Session, Setup};

/// `VA_STATUS_ERROR_RESOLUTION_NOT_SUPPORTED`, which drivers answer a size below their least
/// with when the session is made: the driver can't decode the stream.
const RESOLUTION_NOT_SUPPORTED: i32 = 0x13;

/// The most surfaces a session makes: one per slot of the largest decoded picture buffer.
const MOST_SURFACES: u8 = 32;

/// Opens a session for `format` on the node numbered `device`, or on the first whose driver
/// decodes it with one of `profiles`, and names it: the node and the driver's description.
pub(crate) fn open(
    vaapi: &Vaapi,
    device: Option<usize>,
    format: &Format,
    profiles: &[i32],
    limits: &Limits,
) -> Result<(Session, String), DecodeError> {
    let count = vaapi.nodes.len();
    let devices: Vec<usize> = match device {
        Some(index) if index < count => vec![index],
        Some(_) => return Err(unsupported("there's no render node of that number")),
        None => (0..count).collect(),
    };
    if format.slots == 0 || format.slots > MOST_SURFACES {
        return Err(DecodeError::Internal(
            "a decoded picture buffer of no slots or too many",
        ));
    }
    // The reason given is the first from a node whose driver started, as it says what stands in
    // the way; failing that, the last node's.
    let mut why = unsupported("there's no render node");
    let mut specific = false;
    for index in devices {
        let Some(node) = vaapi.nodes.get(index) else {
            continue;
        };
        let display = match Display::open(&vaapi.va, &node.path) {
            Ok(display) => display,
            Err(e) => {
                if !specific {
                    why = unsupported(format!("{}: {e}", node.answer.name));
                }
                continue;
            }
        };
        match setup(&display, format, profiles) {
            Ok(setup) => {
                let name = match display.vendor() {
                    Some(vendor) => format!("{}: {vendor}", node.answer.name),
                    None => node.answer.name.clone(),
                };
                match Session::open(display, setup, limits) {
                    Ok(session) => return Ok((session, name)),
                    Err(DecodeError::Va(_, RESOLUTION_NOT_SUPPORTED)) => {
                        let [width, height] = format.coded_extent;
                        why = unsupported(format!("{width}x{height}: the driver refuses the size"));
                        specific = true;
                    }
                    Err(e) => return Err(e),
                }
            }
            Err(e) => {
                if !specific {
                    why = e;
                }
                specific = true;
            }
        }
    }
    Err(why)
}

/// What a session on `display` is opened with for `format`: the first of `profiles` the driver
/// decodes, with its picture format and a size it takes.
fn setup(display: &Display, format: &Format, profiles: &[i32]) -> Result<Setup, DecodeError> {
    let listed = display
        .profiles()
        .map_err(|e| unsupported(format!("the driver's profiles: {e}")))?;
    let (rt, fourcc) = match format.bit_depth {
        8 => (rt_format::YUV420, FOURCC_NV12),
        10 => (rt_format::YUV420_10, FOURCC_P010),
        _ => return Err(unsupported("a bit depth other than 8 or 10")),
    };
    let mut why = unsupported(format!(
        "the driver decodes none of {}",
        profiles
            .iter()
            .map(|&p| names::profile(p))
            .collect::<Vec<_>>()
            .join(", ")
    ));
    for &profile in profiles.iter().filter(|p| listed.contains(p)) {
        let decodes = display
            .entrypoints(profile)
            .is_ok_and(|e| e.contains(&entrypoint::VLD));
        if !decodes {
            continue;
        }
        let types = [
            attrib::RT_FORMAT,
            attrib::MAX_PICTURE_WIDTH,
            attrib::MAX_PICTURE_HEIGHT,
        ];
        let values = display
            .attributes(profile, entrypoint::VLD, &types)
            .map_err(|e| unsupported(format!("the driver's attributes: {e}")))?;
        let value = |i: usize| {
            values
                .get(i)
                .copied()
                .filter(|&v| v != ATTRIB_NOT_SUPPORTED)
        };
        if value(0).is_some_and(|v| v & rt == 0) {
            why = unsupported(format!(
                "{} without this bit depth",
                names::profile(profile)
            ));
            continue;
        }
        let [width, height] = format.coded_extent;
        let wide = value(1).is_some_and(|max| width > max);
        let tall = value(2).is_some_and(|max| height > max);
        if wide || tall {
            why = unsupported(format!("{width}x{height}, larger than the driver decodes"));
            continue;
        }
        return Ok(Setup {
            profile,
            rt_format: rt,
            fourcc,
            extent: format.coded_extent,
            surfaces: usize::from(format.slots),
            progressive: !format.interlaced,
        });
    }
    Err(why)
}
