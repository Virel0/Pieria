use std::ops::ControlFlow;
use std::path::PathBuf;

use pieria_core::Limits;
use pieria_gpu::picture::{Colour, Matrix, Transfer};

use super::super::Wanted;
use super::*;

/// The chunks of the video track of `crates/pieria-cli/tests/files/NAME`, a WebM file, in
/// order.
fn chunks(name: &str) -> Vec<Vec<u8>> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name);
    let file = std::fs::File::open(path).unwrap();
    let limits = Limits::default();
    let mkv = pieria_mkv::read(&file, &limits).unwrap();
    let mut out = Vec::new();
    pieria_mkv::each_frame(&file, &mkv, &[1], None, &limits, |f| {
        out.push(f.data);
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    out
}

fn container(primaries: u8, transfer: u8, matrix: u8) -> pieria_probe::Colour {
    pieria_probe::Colour {
        primaries,
        transfer,
        matrix,
        full_range: None,
    }
}

/// What `stream` makes of `name`'s chunks in a container described as `described`.
fn seen(name: &str, described: Option<pieria_probe::Colour>) -> Stream {
    let mut colour = Vp9Colour::new(described.as_ref());
    let mut stream = Stream::default();
    for chunk in chunks(name) {
        colour.see(&chunk, &mut stream);
    }
    stream
}

fn described(primaries: u8, transfer: u8, matrix: u8, full_range: bool) -> Option<Described> {
    Some(Described {
        primaries,
        transfer,
        matrix,
        full_range,
    })
}

#[test]
fn takes_the_matrix_and_range_from_the_frame_headers() {
    // The headers say BT.709 at full range; VP9 has no primaries or transfer of its own.
    let stream = seen("vp9-bt709-full-256x144.webm", None);
    assert!(stream.sequence);
    assert_eq!(stream.colour, described(2, 2, 1, true));
    assert_eq!((stream.height, stream.siting), (144, 0));
    // The container gives those, but not a matrix the headers name.
    let stream = seen("vp9-bt709-full-256x144.webm", Some(container(1, 1, 9)));
    assert_eq!(stream.colour, described(1, 1, 1, true));
    let mut wanted = Wanted::default();
    wanted.take("--matrix", "bt601");
    let p = stream.process(&wanted).unwrap().unwrap();
    let from = Matrix::Bt709;
    let to = Matrix::Bt601;
    assert_eq!(p.colour, Colour::Matrix { from, to });
    assert!(p.input_full_range && p.output_full_range);
}

#[test]
fn takes_the_transfer_to_tone_map_from_the_container() {
    let pq = Some(container(9, 16, 9));
    let stream = seen("vp9-pq-256x144.webm", pq);
    assert_eq!(stream.colour, described(9, 16, 9, false));
    let mut wanted = Wanted::default();
    wanted.take("--tonemap", "sdr");
    let p = stream.process(&wanted).unwrap().unwrap();
    assert!(
        matches!(
            p.colour,
            Colour::ToneMap {
                transfer: Transfer::Pq,
                ..
            }
        ),
        "{p:?}"
    );
    // Without the container's word, nothing says the stream is PQ.
    let stream = seen("vp9-pq-256x144.webm", None);
    assert_eq!(stream.colour, described(2, 2, 9, false));
    assert_eq!(stream.process(&wanted).unwrap_err().code, 4);
    // BT.2020's luminance is the container's where it says constant.
    let stream = seen("vp9-pq-256x144.webm", Some(container(9, 16, 10)));
    assert_eq!(stream.colour, described(9, 16, 10, false));
}

#[test]
fn takes_an_unknown_matrix_from_the_container() {
    // libvpx's default, CS_UNKNOWN, through frames hidden in superframes.
    let stream = seen("vp9-altref-256x144.webm", Some(container(1, 1, 1)));
    assert_eq!(stream.colour, described(1, 1, 1, false));
    let stream = seen("vp9-altref-256x144.webm", None);
    assert_eq!(stream.colour, described(2, 2, 2, false));
}

#[test]
fn reads_nothing_before_a_key_frame() {
    let all = chunks("vp9-bt709-full-256x144.webm");
    let mut colour = Vp9Colour::new(None);
    let mut stream = Stream::default();
    for chunk in all.iter().skip(1) {
        colour.see(chunk, &mut stream);
    }
    assert!(!stream.sequence);
    // An empty chunk is lost, and the key frame after it read.
    colour.see(&[], &mut stream);
    colour.see(&all[0], &mut stream);
    assert_eq!(stream.colour, described(2, 2, 1, true));
}

#[test]
fn maps_every_colour_space_to_its_matrix() {
    let config = |color_space| ColorConfig {
        bit_depth: 8,
        color_space,
        color_range: false,
        subsampling: [true, true],
    };
    // 7.2.2's colour spaces: unknown and reserved left to the container, BT.2020's luminance
    // too where it says constant.
    for (container, want) in [
        (None, [2, 6, 1, 6, 7, 9, 2, 0]),
        (Some(container(1, 1, 5)), [5, 6, 1, 6, 7, 9, 5, 0]),
        (Some(container(9, 16, 10)), [10, 6, 1, 6, 7, 10, 10, 0]),
    ] {
        let colour = Vp9Colour::new(container.as_ref());
        let got: Vec<u8> = (0..8).map(|cs| colour.colour(&config(cs)).matrix).collect();
        assert_eq!(got, want, "{container:?}");
    }
}
