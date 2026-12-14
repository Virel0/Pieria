use pieria_gpu::encode::RateControl;

use super::*;
use crate::transcode::encoders::VideoCodec;

fn wanted(choice: Choice, device: Option<usize>) -> Wanted {
    Wanted {
        codec: VideoCodec::H264,
        choice,
        rate_control: RateControl::ConstantQp(23),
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
fn auto_after_the_processor_decoded_takes_one_gpu() {
    let (vulkan, nodes) = machine();
    let cpu = on("cpu", "processor");
    // The first Vulkan device, or `--device`'s, then the render node on the same GPU only.
    let got = placements(&wanted(Choice::Auto, None), &cpu, &vulkan, &nodes).unwrap();
    assert_eq!(got, [Placement::Vulkan(Some(0))]);
    let got = placements(&wanted(Choice::Auto, Some(1)), &cpu, &vulkan, &nodes).unwrap();
    assert_eq!(got, [Placement::Vulkan(Some(1)), Placement::Vaapi(Some(0))]);
    // Without Vulkan devices, the render node `--device` numbers, or the first.
    let got = placements(&wanted(Choice::Auto, None), &cpu, &[], &nodes).unwrap();
    assert_eq!(got, [Placement::Vaapi(Some(0))]);
    let got = placements(&wanted(Choice::Auto, Some(1)), &cpu, &[], &nodes).unwrap();
    assert_eq!(got, [Placement::Vaapi(Some(1))]);
    // No GPU at all, or no node of that number: status 4, saying so.
    let refused = placements(&wanted(Choice::Auto, None), &cpu, &[], &[]).unwrap_err();
    assert_eq!(refused.code, 4);
    assert!(refused.message.contains("processor"), "{}", refused.message);
    let refused = placements(&wanted(Choice::Auto, Some(2)), &cpu, &[], &nodes);
    assert_eq!(refused.unwrap_err().code, 4);
    // An encoder named is used as named.
    let got = placements(&wanted(Choice::Nvenc, Some(1)), &cpu, &vulkan, &nodes).unwrap();
    assert_eq!(got, [Placement::Nvenc(Some(1))]);
}
