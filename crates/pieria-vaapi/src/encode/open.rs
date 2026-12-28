//! Opening an encoding session on the render node whose driver encodes the settings.

use std::sync::Arc;

use pieria_core::Limits;
use pieria_gpu::encode::Settings;

use super::error::{EncodeError, unsupported};
use super::params::Param;
use super::plan::{Caps, Codec, Plan, plan};
use super::stream::Hardware;
use crate::ffi::enc::attrib as enc_attrib;
use crate::ffi::enc_hevc::attrib as hevc_attrib;
use crate::ffi::{ATTRIB_NOT_SUPPORTED, Id, attrib, entrypoint};
use crate::lent::Picture;
use crate::names;
use crate::nodes::Node;
use crate::sys::{Display, EncodeSession, EncodeSetup, Libva};

/// Pictures in flight: each has its own source surface and coded buffer, so the GPU encodes
/// one while the next is read and uploaded. More were no faster, and each takes two pictures of
/// the GPU's memory (`docs/decisions/gpu-vaapi-encode.md`).
const SLOTS: usize = 2;

/// Why a node didn't take the settings.
#[derive(Debug)]
pub(super) enum Refusal {
    /// No driver started on it, or it couldn't be opened.
    NoDriver(EncodeError),
    /// Its driver started but doesn't encode the settings, or opening the session failed.
    Driver(EncodeError),
}

/// Opens a session for `settings` in `codec` on `node`: its plan, the session, and its name
/// (the node and the driver's description). It works on `beside`'s display where that is
/// `node`'s, so it can take the pictures lent there, and on a display of its own elsewhere.
pub(super) fn open_on(
    (va, beside): (&Libva, Option<&Picture>),
    node: &Node,
    codec: Codec,
    settings: &Settings,
    driver_headers: bool,
    limits: &Limits,
) -> Result<(EncodeSession, Plan, String), Refusal> {
    let shared = beside
        .map(Picture::display)
        .filter(|d| d.node_name() == node.answer.name);
    let display =
        match shared {
            Some(display) => Arc::clone(display),
            None => Arc::new(Display::open(va, &node.path).map_err(|e| {
                Refusal::NoDriver(unsupported(format!("{}: {e}", node.answer.name)))
            })?),
        };
    let caps = caps(&display, codec).map_err(Refusal::Driver)?;
    let plan = plan(settings, codec, &caps, driver_headers).map_err(Refusal::Driver)?;
    let in_flight = u64::from(plan.coded_capacity) * SLOTS as u64;
    limits
        .allocation(in_flight, 0)
        .map_err(|e| Refusal::Driver(e.into()))?;
    let name = display.description();
    let setup = EncodeSetup {
        profile: codec.profile(),
        entrypoint: caps.entrypoint,
        rt_format: codec.rt_format(),
        fourcc: codec.fourcc(),
        rate_control: plan.rate_control,
        packed_headers: plan.packed_headers(),
        size: [settings.width, settings.height],
        coded: plan.coded_extent,
        sample_bytes: codec.sample_bytes(),
        slots: SLOTS,
        coded_capacity: plan.coded_capacity,
    };
    let session = EncodeSession::open(display, setup, limits).map_err(Refusal::Driver)?;
    Ok((session, plan, name))
}

/// What the driver on `display` answers for encoding `codec`: through `VAEntrypointEncSlice`
/// where it offers it, else `VAEntrypointEncSliceLP`.
fn caps(display: &Display, codec: Codec) -> Result<Caps, EncodeError> {
    let profile = codec.profile();
    let listed = display
        .profiles()
        .map_err(|e| unsupported(format!("the driver's profiles: {e}")))?;
    let entrypoints = if listed.contains(&profile) {
        display.entrypoints(profile).unwrap_or_default()
    } else {
        Vec::new()
    };
    let chosen = [entrypoint::ENC_SLICE, entrypoint::ENC_SLICE_LP]
        .into_iter()
        .find(|e| entrypoints.contains(e))
        .ok_or_else(|| {
            unsupported(format!(
                "the driver doesn't encode {}",
                names::profile(profile)
            ))
        })?;
    let types = [
        attrib::RT_FORMAT,
        enc_attrib::RATE_CONTROL,
        enc_attrib::PACKED_HEADERS,
        enc_attrib::MAX_REF_FRAMES,
        enc_attrib::QUALITY_RANGE,
        attrib::MAX_PICTURE_WIDTH,
        attrib::MAX_PICTURE_HEIGHT,
    ];
    let values = display
        .attributes(profile, chosen, &types)
        .map_err(|e| unsupported(format!("the driver's attributes: {e}")))?;
    let [
        rt_formats,
        rate_control,
        packed_headers,
        max_ref_frames,
        quality_range,
        max_width,
        max_height,
    ] = <[u32; 7]>::try_from(values).map_err(|_| EncodeError::Driver("attributes out of shape"))?;
    // H.265's own: asked apart, as a driver may refuse attribute types it doesn't know.
    let hevc = if codec.is_hevc() {
        let types = [hevc_attrib::FEATURES, hevc_attrib::BLOCK_SIZES];
        display
            .attributes(profile, chosen, &types)
            .ok()
            .and_then(|v| <[u32; 2]>::try_from(v).ok())
            .unwrap_or([ATTRIB_NOT_SUPPORTED; 2])
    } else {
        [ATTRIB_NOT_SUPPORTED; 2]
    };
    // Asked apart, as a driver may refuse an attribute type it doesn't know; no answer leaves
    // both directions open (va.h).
    let prediction_direction = display
        .attributes(profile, chosen, &[enc_attrib::PREDICTION_DIRECTION])
        .ok()
        .and_then(|v| v.first().copied())
        .unwrap_or(ATTRIB_NOT_SUPPORTED);
    Ok(Caps {
        entrypoint: chosen,
        rt_formats,
        rate_control,
        packed_headers,
        max_ref_frames,
        quality_range,
        max_width,
        max_height,
        hevc_features: hevc[0],
        hevc_block_sizes: hevc[1],
        prediction_direction,
    })
}

/// The first of `candidates` that `attempt` opens. Every candidate is tried until one works;
/// when none does, the reason given is the first from a node whose driver started, as it says
/// what stands in the way, failing that the last node's.
pub(super) fn first_that_works<C, T>(
    candidates: impl IntoIterator<Item = C>,
    mut attempt: impl FnMut(C) -> Result<T, Refusal>,
) -> Result<T, EncodeError> {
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

impl Hardware for EncodeSession {
    type Lent = Picture;

    fn slots(&self) -> usize {
        EncodeSession::slots(self)
    }

    fn reconstructed(&self, index: usize) -> Id {
        EncodeSession::reconstructed(self, index)
    }

    fn coded(&self, slot: usize) -> Id {
        EncodeSession::coded(self, slot)
    }

    fn upload(&mut self, slot: usize, picture: &[u8]) -> Result<(), EncodeError> {
        EncodeSession::upload(self, slot, picture)
    }

    fn accept(&mut self, slot: usize, picture: Picture) -> Result<(), EncodeError> {
        EncodeSession::accept(self, slot, picture)
    }

    fn encode(&mut self, slot: usize, params: &[Param]) -> Result<(), EncodeError> {
        EncodeSession::encode(self, slot, params)
    }

    fn peek(&mut self, slot: usize, out: &mut Vec<u8>, max: usize) -> Result<(), EncodeError> {
        EncodeSession::peek(self, slot, out, max)
    }

    fn read(&mut self, slot: usize, out: &mut Vec<u8>, max: usize) -> Result<(), EncodeError> {
        EncodeSession::read(self, slot, out, max)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tries_the_next_node_after_a_session_fails() {
        let opened = first_that_works([0, 1, 2], |n| match n {
            0 => Err(Refusal::NoDriver(unsupported("no driver"))),
            1 => Err(Refusal::Driver(EncodeError::Va("vaCreateContext", 0x02))),
            _ => Ok(n),
        });
        assert_eq!(opened, Ok(2));
    }

    #[test]
    fn gives_the_first_drivers_reason_when_none_works() {
        let refused = first_that_works([0, 1, 2], |n| match n {
            1 => Err::<(), _>(Refusal::Driver(unsupported("no CBR"))),
            _ => Err(Refusal::NoDriver(unsupported("no driver"))),
        });
        assert_eq!(refused, Err(unsupported("no CBR")));
    }
}
