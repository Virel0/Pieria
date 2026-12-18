use std::path::PathBuf;

use super::*;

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
