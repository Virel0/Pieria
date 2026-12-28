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

/// The most slots a session makes surfaces for: those of the largest decoded picture buffer.
const MOST_SURFACES: u8 = 32;

/// Opens a session for `format` on the node numbered `device`, or on the first whose driver
/// decodes it with one of `profiles`, and names it: the node and the driver's description. It has
/// `spare` surfaces beyond the slots', for pictures lent.
pub(crate) fn open(
    vaapi: &Vaapi,
    device: Option<usize>,
    (format, profiles, spare): (&Format, &[i32], usize),
    limits: &Limits,
) -> Result<(Session, String), DecodeError> {
    let devices = numbered(vaapi, device)?;
    if format.slots == 0 || format.slots > MOST_SURFACES {
        return Err(DecodeError::Internal(
            "a decoded picture buffer of no slots or too many",
        ));
    }
    first_that_works(devices, |index| {
        let display = display(vaapi, index)?;
        let setup = Setup {
            spare,
            ..setup(&display, format, profiles).map_err(Refusal::Driver)?
        };
        let name = display.description();
        match Session::open(display, setup, limits) {
            Ok(session) => Ok((session, name)),
            Err(DecodeError::Va(_, RESOLUTION_NOT_SUPPORTED)) => {
                let [width, height] = format.coded_extent;
                let why = format!("{width}x{height}: the driver refuses the size");
                Err(Refusal::Driver(unsupported(why)))
            }
            Err(e) => Err(Refusal::Driver(e)),
        }
    })
}

/// The numbers of the render nodes to try: `device`'s alone, or without one all of them.
pub(crate) fn numbered(vaapi: &Vaapi, device: Option<usize>) -> Result<Vec<usize>, DecodeError> {
    let count = vaapi.nodes.len();
    match device {
        Some(index) if index < count => Ok(vec![index]),
        Some(_) => Err(unsupported("there's no render node of that number")),
        None => Ok((0..count).collect()),
    }
}

/// libva's display on the render node numbered `index`.
pub(crate) fn display(vaapi: &Vaapi, index: usize) -> Result<Display, Refusal> {
    let node = vaapi
        .nodes
        .get(index)
        .ok_or(Refusal::NoDriver(unsupported("there's no render node")))?;
    Display::open(&vaapi.va, &node.path)
        .map_err(|e| Refusal::NoDriver(unsupported(format!("{}: {e}", node.answer.name))))
}

/// Why a node didn't take a stream.
#[derive(Debug)]
pub(crate) enum Refusal {
    /// No driver started on it, or it couldn't be opened.
    NoDriver(DecodeError),
    /// Its driver started but doesn't decode the stream, or opening the session failed.
    Driver(DecodeError),
}

/// The first of `candidates` that `attempt` opens. Every candidate is tried until one works,
/// whatever stopped the ones before; when none does, the reason given is the first from a node
/// whose driver started, as it says what stands in the way, failing that the last node's.
pub(crate) fn first_that_works<C, T>(
    candidates: impl IntoIterator<Item = C>,
    mut attempt: impl FnMut(C) -> Result<T, Refusal>,
) -> Result<T, DecodeError> {
    let mut why = unsupported("there's no render node");
    let mut specific = false;
    for candidate in candidates {
        match attempt(candidate) {
            Ok(opened) => return Ok(opened),
            Err(Refusal::NoDriver(e)) if !specific => why = e,
            Err(Refusal::NoDriver(_)) => {}
            Err(Refusal::Driver(e)) => {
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
            slots: usize::from(format.slots),
            spare: 0,
            progressive: !format.interlaced,
        });
    }
    Err(why)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tries_the_next_node_after_a_session_fails() {
        let opened = first_that_works([0, 1, 2], |n| match n {
            0 => Err(Refusal::NoDriver(unsupported("no driver"))),
            1 => Err(Refusal::Driver(DecodeError::Va("vaCreateSurfaces", 0x02))),
            _ => Ok(n),
        });
        assert_eq!(opened, Ok(2));
    }

    #[test]
    fn gives_the_first_drivers_reason_when_none_works() {
        let refused = first_that_works([0, 1, 2], |n| match n {
            1 => Err::<(), _>(Refusal::Driver(DecodeError::Va("vaCreateConfig", 0x0c))),
            _ => Err(Refusal::NoDriver(unsupported("no driver"))),
        });
        assert_eq!(refused, Err(DecodeError::Va("vaCreateConfig", 0x0c)));
        let refused = first_that_works([0, 1], |_| -> Result<(), _> {
            Err(Refusal::NoDriver(unsupported("no driver")))
        });
        assert_eq!(refused, Err(unsupported("no driver")));
    }
}
