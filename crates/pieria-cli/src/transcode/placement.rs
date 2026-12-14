//! Which encoders `pieria transcode` tries, and on which device: as `--encoder` names it, or with
//! `auto` only on the GPU that decoded the stream. A machine may have two GPUs (a discrete one
//! and the processor's own); `auto` never moves the work to the other one, so a refusal on the
//! decoding GPU ends the run (status 4) rather than wakes a GPU the host didn't choose. A stream
//! decoded on the processor has no such GPU: `auto` then takes one GPU, `--device`'s or the
//! first, as Vulkan lists them or, without Vulkan devices, as the render nodes are numbered.
//!
//! The Vulkan device that decoded is known by its number, so two cards of one name are told
//! apart; devices are then matched by their place on the PCI bus: Vulkan's devices as `pieria
//! gpu` lists them, and the render nodes by their device numbers in sysfs, which needs no driver
//! to be opened.

use super::encoders::{Choice, Wanted};
use crate::Failure;

/// The device that decoded: its interface (`vulkan`, `vaapi` or `cpu`), its name as the decoder
/// gives it (a render node's starts with the node's name, then a colon), and for Vulkan its
/// number in the order `pieria gpu` lists devices, as two devices may share a name.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct DecodedOn {
    pub(crate) api: &'static str,
    pub(crate) name: String,
    pub(crate) index: Option<usize>,
}

/// A device as a list gives it: its name and its place on the PCI bus, if known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Seen {
    pub(crate) name: String,
    pub(crate) pci_bus: Option<String>,
}

/// An encoder to try, and its device in its own interface's numbering (none: its own choice).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Placement {
    Vulkan(Option<usize>),
    Vaapi(Option<usize>),
    Nvenc(Option<usize>),
}

/// The encoders to try, in order. `--encoder vulkan`, `vaapi` and `nvenc` give one each, on
/// `--device`. `auto` gives Vulkan Video then VA-API, each only on the GPU `on` names among
/// `vulkan` (Vulkan's devices) and `nodes` (the render nodes), or for a stream decoded on the
/// processor on the one GPU `--device` numbers (the first by default); none found is status 4.
pub(crate) fn placements(
    wanted: &Wanted,
    on: &DecodedOn,
    vulkan: &[Seen],
    nodes: &[Seen],
) -> Result<Vec<Placement>, Failure> {
    let device = wanted.device;
    match wanted.choice {
        Choice::Vulkan => return Ok(vec![Placement::Vulkan(device)]),
        Choice::Vaapi => return Ok(vec![Placement::Vaapi(device)]),
        Choice::Nvenc => return Ok(vec![Placement::Nvenc(device)]),
        Choice::Auto => {}
    }
    let unique = |list: &[Seen], found: &dyn Fn(&Seen) -> bool| {
        let mut matching = list.iter().enumerate().filter(|(_, s)| found(s));
        match (matching.next(), matching.next()) {
            (Some((i, _)), None) => Some(i),
            _ => None,
        }
    };
    // A Vulkan device, and the render node on its place on the PCI bus.
    let with_node = |at: Option<usize>| {
        let pci = at
            .and_then(|i| vulkan.get(i))
            .and_then(|s| s.pci_bus.clone());
        let node = pci.and_then(|p| unique(nodes, &|s| s.pci_bus.as_ref() == Some(&p)));
        (at, node)
    };
    let (vulkan_at, node_at) = match on.api {
        "vulkan" => with_node(
            device
                .or(on.index)
                .or_else(|| unique(vulkan, &|s| s.name == on.name)),
        ),
        "cpu" if !vulkan.is_empty() => with_node(Some(device.unwrap_or(0))),
        "cpu" => (None, Some(device.unwrap_or(0)).filter(|&i| i < nodes.len())),
        "vaapi" => {
            let node_name = on.name.split(':').next().unwrap_or_default();
            let at = unique(nodes, &|s| s.name == node_name);
            let pci = at
                .and_then(|i| nodes.get(i))
                .and_then(|s| s.pci_bus.clone());
            let gpu = pci.and_then(|p| unique(vulkan, &|s| s.pci_bus.as_ref() == Some(&p)));
            (gpu, at)
        }
        _ => (None, None),
    };
    let mut out = Vec::with_capacity(2);
    out.extend(vulkan_at.map(|i| Placement::Vulkan(Some(i))));
    out.extend(node_at.map(|i| Placement::Vaapi(Some(i))));
    if out.is_empty() {
        let why = match on.api {
            "cpu" => "no GPU found to encode the stream decoded on the processor",
            _ => "no encoder found on the GPU that decoded the stream",
        };
        return Err(Failure::new(4, why));
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
