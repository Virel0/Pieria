//! Which encoders `pieria transcode` tries, and on which device: as `--encoder` names it, or with
//! `auto` only on the GPU that decoded the stream. A machine may have two GPUs (a discrete one
//! and the processor's own); `auto` never moves the work to the other one, so a refusal on the
//! decoding GPU ends the run (status 4) rather than wakes a GPU the host didn't choose.
//!
//! A stream decoded on the processor has no such GPU ([`after_processor`]). `--device` then
//! numbers the encoder's GPU as it does after a GPU's decoding: that Vulkan device, then the
//! render node on the same GPU; without Vulkan devices, that render node. Without `--device`,
//! the GPUs that list encoding of the codec at the depth asked for are tried in order, each
//! Vulkan device that isn't the processor's (lavapipe's, say) before any render node, as `auto`
//! tries Vulkan Video before VA-API, and the first that opens an encoder for the settings is
//! taken ([`first_taken`]). This is settled before decoding starts: none is status 4, but for
//! H.264 at 8 bits and H.265 at 8 or 10, which then go to the processor's encoder. That one is taken after a GPU's
//! decoding too, where the GPU has no encoder that takes the settings and no other GPU lists one
//! ([`elsewhere`]).
//!
//! The Vulkan device that decoded is known by its number, so two cards of one name are told
//! apart; devices are then matched by their place on the PCI bus: Vulkan's devices as `pieria
//! gpu` lists them, and the render nodes by their device numbers in sysfs, which needs no driver
//! to be opened.

use super::encoders::{Choice, Wanted};
use crate::Failure;

/// The device that decoded: its interface (`vulkan`, `vaapi` or `nvdec`), its name as the decoder gives
/// it (a render node's starts with the node's name, then a colon), and for Vulkan its number in
/// the order `pieria gpu` lists devices, as two devices may share a name.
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
    /// The processor's encoder.
    Processor,
}

/// The encoders to try, in order. `--encoder vulkan`, `vaapi` and `nvenc` give one each, on
/// `--device`. `auto` gives Vulkan Video then VA-API, each only on the GPU `on` names among
/// `vulkan` (Vulkan's devices) and `nodes` (the render nodes); none found is status 4.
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
        Choice::Cpu => return Ok(vec![Placement::Processor]),
        Choice::Auto => {}
    }
    let (vulkan_at, node_at) = match on.api {
        "vulkan" => {
            let at = device
                .or(on.index)
                .or_else(|| unique(vulkan, &|s| s.name == on.name));
            let pci = at
                .and_then(|i| vulkan.get(i))
                .and_then(|s| s.pci_bus.clone());
            let node = pci.and_then(|p| unique(nodes, &|s| s.pci_bus.as_ref() == Some(&p)));
            (at, node)
        }
        "vaapi" => {
            let node_name = on.name.split(':').next().unwrap_or_default();
            let at = unique(nodes, &|s| s.name == node_name);
            let pci = at
                .and_then(|i| nodes.get(i))
                .and_then(|s| s.pci_bus.clone());
            let gpu = pci.and_then(|p| unique(vulkan, &|s| s.pci_bus.as_ref() == Some(&p)));
            (gpu, at)
        }
        // NVDEC numbers CUDA's devices, so `--device` says nothing of Vulkan's: the one device
        // of the decoder's name.
        "nvdec" => {
            let at = unique(vulkan, &|s| s.name == on.name);
            let pci = at
                .and_then(|i| vulkan.get(i))
                .and_then(|s| s.pci_bus.clone());
            let node = pci.and_then(|p| unique(nodes, &|s| s.pci_bus.as_ref() == Some(&p)));
            (at, node)
        }
        _ => (None, None),
    };
    let mut out = Vec::with_capacity(2);
    out.extend(vulkan_at.map(|i| Placement::Vulkan(Some(i))));
    out.extend(node_at.map(|i| Placement::Vaapi(Some(i))));
    if out.is_empty() {
        return Err(Failure::new(
            4,
            "no encoder found on the GPU that decoded the stream",
        ));
    }
    Ok(out)
}

/// The place in `list` of the one entry `found` takes, if exactly one.
fn unique(list: &[Seen], found: &dyn Fn(&Seen) -> bool) -> Option<usize> {
    let mut matching = list.iter().enumerate().filter(|(_, s)| found(s));
    match (matching.next(), matching.next()) {
        (Some((i, _)), None) => Some(i),
        _ => None,
    }
}

/// Why `transcode` stops before decoding on the processor: no GPU here encodes what's asked.
pub(crate) const NO_GPU_ENCODER: &str =
    "no GPU encoder found for the stream to be decoded on the processor";

/// Which GPUs list encoding of the codec at the depth asked for: each Vulkan device, in the
/// order `pieria gpu` lists them, never one of type `cpu`; and each render node, in VA-API's
/// numbering.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Encodes {
    pub(crate) vulkan: Vec<bool>,
    pub(crate) nodes: Vec<bool>,
}

/// Whether a GPU other than the one whose encoders were `tried` lists encoding in `encodes`:
/// `auto` then neither moves the work there nor to the processor.
pub(crate) fn elsewhere(tried: &[Placement], encodes: &Encodes) -> bool {
    let other = |list: &[bool], placed: fn(Option<usize>) -> Placement| {
        (0..)
            .zip(list)
            .any(|(i, &lists)| lists && !tried.contains(&placed(Some(i))))
    };
    other(&encodes.vulkan, Placement::Vulkan) || other(&encodes.nodes, Placement::Vaapi)
}

/// The encoders to try with `--encoder auto` for a stream decoded on the processor: with
/// `--device`, that Vulkan device then the render node on its GPU, or without Vulkan devices
/// that render node; without it, every Vulkan device `encodes` lists, then every render node it
/// lists. None is status 4 ([`NO_GPU_ENCODER`]).
pub(crate) fn after_processor(
    device: Option<usize>,
    vulkan: &[Seen],
    nodes: &[Seen],
    encodes: &Encodes,
) -> Result<Vec<Placement>, Failure> {
    let out: Vec<Placement> = match device {
        Some(at) if !vulkan.is_empty() => {
            let pci = vulkan.get(at).and_then(|s| s.pci_bus.clone());
            let node = pci.and_then(|p| unique(nodes, &|s| s.pci_bus.as_ref() == Some(&p)));
            let mut out = vec![Placement::Vulkan(Some(at))];
            out.extend(node.map(|i| Placement::Vaapi(Some(i))));
            out
        }
        Some(at) => (at < nodes.len())
            .then_some(Placement::Vaapi(Some(at)))
            .into_iter()
            .collect(),
        None => {
            let listed = |list: &[bool]| -> Vec<usize> {
                (0..list.len())
                    .filter(|&i| list.get(i) == Some(&true))
                    .collect()
            };
            let on_vulkan = listed(&encodes.vulkan)
                .into_iter()
                .map(|i| Placement::Vulkan(Some(i)));
            let on_nodes = listed(&encodes.nodes)
                .into_iter()
                .map(|i| Placement::Vaapi(Some(i)));
            on_vulkan.chain(on_nodes).collect()
        }
    };
    if out.is_empty() {
        return Err(Failure::new(4, NO_GPU_ENCODER));
    }
    Ok(out)
}

/// The first of `placements` whose encoder `opens` opens, in order: one that refuses (status 4)
/// passes to the next, any other failure stops. None taken is status 4 ([`NO_GPU_ENCODER`]).
pub(crate) fn first_taken(
    placements: &[Placement],
    opens: &mut dyn FnMut(Placement) -> Result<(), Failure>,
) -> Result<Placement, Failure> {
    for &placement in placements {
        match opens(placement) {
            Ok(()) => return Ok(placement),
            Err(f) if f.code == 4 => {}
            Err(f) => return Err(f),
        }
    }
    Err(Failure::new(4, NO_GPU_ENCODER))
}

/// A Vulkan device pictures may be processed on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Shader {
    pub(crate) seen: Seen,
    /// NVIDIA's, by its PCI vendor ID.
    pub(crate) nvidia: bool,
    /// Whether it's a GPU, not the processor (lavapipe, say).
    pub(crate) gpu: bool,
}

/// The Vulkan device, among `vulkan` in `pieria gpu`'s order, that processes pictures decoded on
/// the processor for the encoder placed at `encoder`: the same GPU's, found as [`placements`]
/// finds one GPU in both interfaces, or for NVENC the one NVIDIA device. An encoder left to
/// choose its own device says nothing of where, nor does the processor's: then the first GPU. None
/// is status 4.
pub(crate) fn processing(
    encoder: Placement,
    vulkan: &[Shader],
    nodes: &[Seen],
) -> Result<usize, Failure> {
    let one = |found: &dyn Fn(&Shader) -> bool| {
        let mut matching = vulkan.iter().enumerate().filter(|(_, s)| found(s));
        match (matching.next(), matching.next()) {
            (Some((i, _)), None) => Some(i),
            _ => None,
        }
    };
    let at = match encoder {
        Placement::Vulkan(Some(i)) => (i < vulkan.len()).then_some(i),
        Placement::Vaapi(Some(n)) => nodes
            .get(n)
            .and_then(|s| s.pci_bus.as_ref())
            .and_then(|pci| one(&|s| s.seen.pci_bus.as_ref() == Some(pci))),
        Placement::Nvenc(_) => one(&|s| s.nvidia),
        Placement::Vulkan(None) | Placement::Vaapi(None) | Placement::Processor => {
            vulkan.iter().position(|s| s.gpu)
        }
    };
    let why = match encoder {
        Placement::Processor => ONLY_SCALES,
        _ => NO_SHADER,
    };
    at.ok_or_else(|| Failure::new(4, why))
}

/// Why `transcode` stops before processing pictures decoded on the processor.
pub(crate) const NO_SHADER: &str =
    "no Vulkan device found on the encoder's GPU to process the pictures on";

/// Why it stops before processing on a GPU for the processor's encoder, which only pictures that the
/// processor can't process itself need.
#[cfg(not(feature = "dolby-vision-5"))]
pub(crate) const ONLY_SCALES: &str = "no Vulkan device found for processing that is done on a GPU \
     alone: Dolby Vision profile 5 without tone mapping, or --matrix or --tonemap at 10 bits";
/// The same where the processor does Dolby Vision profile 5 too.
#[cfg(feature = "dolby-vision-5")]
pub(crate) const ONLY_SCALES: &str = "no Vulkan device found for processing that is done on a GPU \
     alone: --tonemap at 10 bits, or --matrix at 10 bits or on Dolby Vision profile 5";

#[cfg(test)]
mod tests;
