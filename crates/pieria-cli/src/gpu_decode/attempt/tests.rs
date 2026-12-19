use std::path::PathBuf;

use super::*;
use pieria_probe::Details;

/// A video stream read from a file takes the container's colour description with it, which
/// VP9's headers need; an elementary stream has none.
#[test]
fn a_file_stream_carries_its_containers_colour() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files/vp9-pq-256x144.webm")
        .into_os_string();
    let chosen = container::choose(&path, None, &Limits::default())
        .unwrap()
        .unwrap();
    let stream = Stream::of_file(&chosen, None, None);
    assert_eq!(stream.codec, Codec::Vp9);
    let colour = stream.colour.unwrap();
    assert_eq!(
        (colour.primaries, colour.transfer, colour.matrix),
        (9, 16, 9)
    );
}

/// VP9's colour reader and tone mapping are given what the container itself says, not the
/// probe's colour, which has the frame's beside it: the MP4 copy has no `colr`, and the WebM
/// file's mastering metadata is its light.
#[test]
fn a_vp9_stream_carries_only_what_its_container_says() {
    let chosen = |name: &str| {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/files")
            .join(name)
            .into_os_string();
        container::choose(&path, None, &Limits::default())
            .unwrap()
            .unwrap()
    };
    let mp4 = chosen("vp9-altref-256x144.mp4");
    assert!(matches!(&mp4.stream.details, Details::Video(v) if v.colour.is_some()));
    let stream = Stream::of_file(&mp4, None, None);
    assert_eq!((stream.colour, stream.light), (None, Light::default()));
    let stream = Stream::of_file(&chosen("vp9-pq-mastering-256x144.webm"), None, None);
    assert_eq!(stream.light.max_cll, Some(400.0));
    assert_eq!(stream.light.mastering_peak, Some(1000.0));
}

/// VC-1's decoders are told the colour the probe reads from its sequence header, through
/// `gpu-decode` and `transcode` alike: BT.709's primaries and transfer, BT.601's matrix.
#[test]
fn a_vc1_stream_carries_the_probes_colour_to_its_decoder() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-probe/tests/files/vc1-advanced.mkv")
        .into_os_string();
    let limits = Limits::default();
    let chosen = container::choose(&path, None, &limits).unwrap().unwrap();
    assert_eq!(chosen.codec, Codec::Vc1);
    let Details::Video(v) = &chosen.stream.details else {
        panic!("not video");
    };
    let probed = v.colour.unwrap();
    assert_eq!(
        (probed.primaries, probed.transfer, probed.matrix),
        (1, 1, 6)
    );
    let stream = Stream::of_file(&chosen, None, None);
    assert_eq!(stream.colour, Some(probed));
    let told = process::Container {
        colour: stream.colour,
        bit_depth: None,
        light: stream.light,
    };
    let colour = told.stream(Codec::Vc1).colour.unwrap();
    assert_eq!(
        (colour.primaries, colour.transfer, colour.matrix),
        (1, 1, 6)
    );
    // `transcode` tells its decoder the same.
    let source = std::fs::File::open(&path).unwrap();
    let mkv = pieria_mkv::read(&source, &limits).unwrap();
    let file = pieria_remux::File::Matroska(&mkv);
    let told = process::Container::for_stream(&file, &chosen.stream, Codec::Vc1);
    assert_eq!(told.colour, Some(probed));
}
