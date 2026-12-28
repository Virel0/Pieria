use pieria_gpu::encode::RateControl;

use super::*;
use crate::transcode::encoders::VideoCodec;

fn wanted(choice: Choice, device: Option<usize>) -> Wanted {
    Wanted {
        codec: VideoCodec::H264,
        choice,
        rate_control: Some(RateControl::ConstantQp(23)),
        quality: None,
        quality_level: 0,
        preset: 4,
        device,
    }
}

fn seen(name: &str, pci_bus: &str) -> Seen {
    Seen {
        name: name.to_owned(),
        pci_bus: Some(pci_bus.to_owned()),
    }
}

/// A machine with a discrete GPU (Vulkan device 0, no render node of its own) and the
/// processor's GPU (Vulkan device 1, render node 0); a second render node on yet another GPU.
fn machine() -> (Vec<Seen>, Vec<Seen>) {
    let vulkan = vec![
        seen("Discrete GPU", "0000:01:00.0"),
        seen("Integrated GPU", "0000:0e:00.0"),
    ];
    let nodes = vec![
        seen("renderD128", "0000:0e:00.0"),
        seen("renderD129", "0000:03:00.0"),
    ];
    (vulkan, nodes)
}

fn on(api: &'static str, name: &str) -> DecodedOn {
    DecodedOn {
        api,
        name: name.to_owned(),
        index: None,
    }
}

#[test]
fn auto_stays_on_the_gpu_that_decoded() {
    let (vulkan, nodes) = machine();
    let auto = wanted(Choice::Auto, None);
    // Decoded on the discrete GPU through Vulkan: its encoder alone, never another GPU's VA-API.
    let got = placements(&auto, &on("vulkan", "Discrete GPU"), &vulkan, &nodes).unwrap();
    assert_eq!(got, [Placement::Vulkan(Some(0))]);
    // Decoded on the processor's GPU: its Vulkan encoder, then its own render node.
    let got = placements(&auto, &on("vulkan", "Integrated GPU"), &vulkan, &nodes).unwrap();
    assert_eq!(got, [Placement::Vulkan(Some(1)), Placement::Vaapi(Some(0))]);
    // Decoded through VA-API on that node: the same GPU's Vulkan device, then the node.
    let name = "renderD128: a driver's description";
    let got = placements(&auto, &on("vaapi", name), &vulkan, &nodes).unwrap();
    assert_eq!(got, [Placement::Vulkan(Some(1)), Placement::Vaapi(Some(0))]);
    // Through VA-API on a GPU Vulkan doesn't list: that node alone.
    let got = placements(&auto, &on("vaapi", "renderD129: other"), &vulkan, &nodes).unwrap();
    assert_eq!(got, [Placement::Vaapi(Some(1))]);
}

#[test]
fn auto_refuses_where_the_decoding_gpu_cant_be_told() {
    let (vulkan, nodes) = machine();
    let auto = wanted(Choice::Auto, None);
    for decoded in [
        on("vulkan", "Unknown GPU"),
        on("vaapi", "renderD200: gone"),
        on("nvdec", "x"),
    ] {
        assert_eq!(
            placements(&auto, &decoded, &vulkan, &nodes)
                .unwrap_err()
                .code,
            4
        );
    }
    // Two devices of one name: which one decoded isn't known, so neither is taken...
    let twins = vec![
        seen("Same GPU", "0000:01:00.0"),
        seen("Same GPU", "0000:02:00.0"),
    ];
    let refused = placements(&auto, &on("vulkan", "Same GPU"), &twins, &nodes);
    assert_eq!(refused.unwrap_err().code, 4);
    // ...unless --device named it, for decoding and encoding both.
    let named = placements(
        &wanted(Choice::Auto, Some(1)),
        &on("vulkan", "Same GPU"),
        &twins,
        &nodes,
    );
    assert_eq!(named.unwrap(), [Placement::Vulkan(Some(1))]);
}

#[test]
fn an_encoder_named_is_used_as_named() {
    let decoded = DecodedOn::default();
    for (choice, placement) in [
        (Choice::Vulkan, Placement::Vulkan(Some(2))),
        (Choice::Vaapi, Placement::Vaapi(Some(2))),
        (Choice::Nvenc, Placement::Nvenc(Some(2))),
    ] {
        let got = placements(&wanted(choice, Some(2)), &decoded, &[], &[]).unwrap();
        assert_eq!(got, [placement]);
    }
}

#[test]
fn two_gpus_of_one_name_are_told_apart_by_their_number() {
    // Two of the same card: the decoder says which one it opened.
    let twins = vec![
        seen("Same GPU", "0000:01:00.0"),
        seen("Same GPU", "0000:02:00.0"),
    ];
    let nodes = vec![
        seen("renderD128", "0000:01:00.0"),
        seen("renderD129", "0000:02:00.0"),
    ];
    let decoded = DecodedOn {
        index: Some(1),
        ..on("vulkan", "Same GPU")
    };
    let got = placements(&wanted(Choice::Auto, None), &decoded, &twins, &nodes).unwrap();
    assert_eq!(got, [Placement::Vulkan(Some(1)), Placement::Vaapi(Some(1))]);
}

#[test]
fn after_the_processor_auto_tries_the_gpus_that_list_encoding_in_order() {
    let (vulkan, nodes) = machine();
    // Vulkan device 0 is the processor's (lavapipe's, say) or lists no encoding: passed over.
    // Device 1 and node 1 list it: Vulkan Video first, then VA-API, as `auto` tries them.
    let encodes = Encodes {
        vulkan: vec![false, true],
        nodes: vec![false, true],
    };
    let got = after_processor(None, &vulkan, &nodes, &encodes).unwrap();
    assert_eq!(got, [Placement::Vulkan(Some(1)), Placement::Vaapi(Some(1))]);
    // Only render nodes list it.
    let nodes_only = Encodes {
        vulkan: vec![false, false],
        nodes: vec![true, true],
    };
    let got = after_processor(None, &vulkan, &nodes, &nodes_only).unwrap();
    assert_eq!(got, [Placement::Vaapi(Some(0)), Placement::Vaapi(Some(1))]);
    // None lists it, or there's no GPU at all: status 4, saying so.
    for (v, n, e) in [
        (&vulkan[..], &nodes[..], Encodes::default()),
        (&[][..], &[][..], Encodes::default()),
    ] {
        let refused = after_processor(None, v, n, &e).unwrap_err();
        assert_eq!(
            (refused.code, refused.message.as_str()),
            (4, NO_GPU_ENCODER)
        );
    }
}

#[test]
fn after_the_processor_device_numbers_the_gpu_as_after_a_gpus_decoding() {
    let (vulkan, nodes) = machine();
    let none = Encodes::default();
    // `--device` numbers Vulkan's devices, whatever they list: that one, then its own node.
    let got = after_processor(Some(1), &vulkan, &nodes, &none).unwrap();
    assert_eq!(got, [Placement::Vulkan(Some(1)), Placement::Vaapi(Some(0))]);
    let got = after_processor(Some(0), &vulkan, &nodes, &none).unwrap();
    assert_eq!(got, [Placement::Vulkan(Some(0))]);
    // Without Vulkan devices, the render nodes; one past them is status 4.
    let got = after_processor(Some(1), &[], &nodes, &none).unwrap();
    assert_eq!(got, [Placement::Vaapi(Some(1))]);
    let refused = after_processor(Some(2), &[], &nodes, &none).unwrap_err();
    assert_eq!(refused.code, 4);
}

#[test]
fn the_first_encoder_that_opens_for_the_settings_is_taken() {
    let tried = [
        Placement::Vulkan(Some(1)),
        Placement::Vaapi(Some(0)),
        Placement::Vaapi(Some(1)),
    ];
    // The first refuses the settings (status 4): the next that opens is taken.
    let mut asked = Vec::new();
    let mut opens = |p| {
        asked.push(p);
        match p {
            Placement::Vulkan(_) => Err(Failure::new(4, "refused")),
            _ => Ok(()),
        }
    };
    assert_eq!(first_taken(&tried, &mut opens).unwrap(), tried[1]);
    assert_eq!(asked, tried[..2]);
    // Another failure stops there; all refusing is status 4, saying no GPU encoder was found.
    let mut failing = |_| Err(Failure::new(5, "driver failed"));
    assert_eq!(first_taken(&tried, &mut failing).unwrap_err().code, 5);
    let mut refusing = |_| Err(Failure::new(4, "refused"));
    let refused = first_taken(&tried, &mut refusing).unwrap_err();
    assert_eq!(
        (refused.code, refused.message.as_str()),
        (4, NO_GPU_ENCODER)
    );
}

#[test]
fn auto_after_nvdec_stays_on_the_card_of_the_decoders_name() {
    let (vulkan, nodes) = machine();
    // CUDA numbers its own devices: `--device` 1 there is no Vulkan device 1, so the name
    // alone tells the card.
    for device in [None, Some(1)] {
        let auto = wanted(Choice::Auto, device);
        let got = placements(&auto, &on("nvdec", "Discrete GPU"), &vulkan, &nodes).unwrap();
        assert_eq!(got, [Placement::Vulkan(Some(0))], "{device:?}");
    }
    // Two cards of one name: neither is taken, even with `--device`.
    let twins = vec![
        seen("Same GPU", "0000:01:00.0"),
        seen("Same GPU", "0000:02:00.0"),
    ];
    let auto = wanted(Choice::Auto, Some(1));
    let refused = placements(&auto, &on("nvdec", "Same GPU"), &twins, &nodes);
    assert_eq!(refused.unwrap_err().code, 4);
    // NVENC by name takes `--device` as CUDA's number, as before.
    let nvenc = wanted(Choice::Nvenc, Some(1));
    let got = placements(&nvenc, &on("nvdec", "Discrete GPU"), &vulkan, &nodes).unwrap();
    assert_eq!(got, [Placement::Nvenc(Some(1))]);
}

/// [`machine`]'s Vulkan devices, and the processor's own (lavapipe, say) before them.
fn shaders() -> Vec<Shader> {
    let (vulkan, _) = machine();
    let software = Shader {
        seen: Seen {
            name: "Software".to_owned(),
            pci_bus: None,
        },
        nvidia: false,
        gpu: false,
    };
    let gpus = vulkan.into_iter().map(|seen| Shader {
        nvidia: seen.name.starts_with("Discrete"),
        gpu: true,
        seen,
    });
    std::iter::once(software).chain(gpus).collect()
}

#[test]
fn the_processors_pictures_are_processed_on_the_encoders_gpu() {
    let (_, nodes) = machine();
    let on = |encoder| processing(encoder, &shaders(), &nodes);
    assert_eq!(on(Placement::Vulkan(Some(2))).unwrap(), 2);
    // The render node's GPU, by its place on the PCI bus.
    assert_eq!(on(Placement::Vaapi(Some(0))).unwrap(), 2);
    // NVENC's number is CUDA's: the one NVIDIA device.
    assert_eq!(on(Placement::Nvenc(None)).unwrap(), 1);
    assert_eq!(on(Placement::Nvenc(Some(0))).unwrap(), 1);
    // An encoder that picks its own device: the first that's a GPU.
    assert_eq!(on(Placement::Vulkan(None)).unwrap(), 1);
    assert_eq!(on(Placement::Vaapi(None)).unwrap(), 1);
}

#[test]
fn processing_never_moves_to_another_gpu() {
    let (_, nodes) = machine();
    let refused = |encoder, vulkan: &[Shader]| {
        let f = processing(encoder, vulkan, &nodes).unwrap_err();
        assert_eq!((f.code, f.message.as_str()), (4, NO_SHADER));
    };
    // Its GPU isn't a Vulkan device, or there's no such device or node.
    refused(Placement::Vaapi(Some(1)), &shaders());
    refused(Placement::Vaapi(Some(7)), &shaders());
    refused(Placement::Vulkan(Some(3)), &shaders());
    // Two NVIDIA devices that CUDA's number doesn't tell apart, or none.
    let mut two = shaders();
    two[2].nvidia = true;
    refused(Placement::Nvenc(Some(0)), &two);
    refused(Placement::Nvenc(None), &shaders()[2..]);
    // Only the processor's own device.
    refused(Placement::Vulkan(None), &shaders()[..1]);
}

#[test]
fn the_processors_encoder_takes_the_first_gpu_to_process_on_or_says_what_needs_one() {
    let (_, nodes) = machine();
    let on = |vulkan: &[Shader]| processing(Placement::Processor, vulkan, &nodes);
    assert_eq!(on(&shaders()).unwrap(), 1);
    let refused = on(&[]).unwrap_err();
    assert_eq!((refused.code, refused.message.as_str()), (4, ONLY_SCALES));
}

#[test]
fn the_processor_encodes_where_it_is_named_whatever_decoded() {
    let (vulkan, nodes) = machine();
    let on = on("vulkan", "Discrete GPU");
    let got = placements(&wanted(Choice::Cpu, None), &on, &vulkan, &nodes).unwrap();
    assert_eq!(got, [Placement::Processor]);
}

#[test]
fn another_gpu_that_lists_encoding_is_told_from_those_tried() {
    let lists = |vulkan: [bool; 2], nodes: [bool; 1]| Encodes {
        vulkan: vulkan.to_vec(),
        nodes: nodes.to_vec(),
    };
    let tried = [Placement::Vulkan(Some(1)), Placement::Vaapi(Some(0))];
    assert!(!elsewhere(&tried, &lists([false, true], [true])));
    assert!(!elsewhere(&tried, &lists([false, false], [false])));
    assert!(elsewhere(&tried, &lists([true, true], [true])));
    // Nothing of the GPU that decoded was tried: whatever lists it is another.
    assert!(elsewhere(&[], &lists([false, false], [true])));
}
