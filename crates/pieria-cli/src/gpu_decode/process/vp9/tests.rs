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

/// What the container of `crates/pieria-cli/tests/files/NAME` says beside its first track.
fn container_of(name: &str) -> Container {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name);
    let file = std::fs::File::open(path).unwrap();
    let limits = Limits::default();
    if name.ends_with(".mp4") {
        let movie = pieria_mp4::read(&file, &limits).unwrap();
        Container::of(&File::Mp4(&movie), 1)
    } else {
        let mkv = pieria_mkv::read(&file, &limits).unwrap();
        Container::of(&File::Matroska(&mkv), 1)
    }
}

#[test]
fn takes_the_light_to_tone_map_from_matroskas_mastering_metadata() {
    // `make.sh` gives the file a mastering display of 0.005 to 1000 cd/m2, MaxCLL 400 and
    // MaxFALL 100.
    let said = container_of("vp9-pq-mastering-256x144.webm");
    let light = Light {
        mastering_peak: Some(1000.0),
        mastering_black: Some(0.005),
        max_cll: Some(400.0),
    };
    assert_eq!(said.light, light);
    assert_eq!(
        said.colour,
        Some(pieria_probe::Colour {
            full_range: Some(false),
            ..container(9, 16, 9)
        })
    );
    assert_eq!(said.bit_depth, None);
    // The stream starts with it for VP9, and tone-maps from its MaxCLL rather than the
    // assumed peak of 1000 cd/m2.
    let mut stream = said.stream(Codec::Vp9);
    let mut colour = Vp9Colour::new(said.colour.as_ref());
    for chunk in chunks("vp9-pq-mastering-256x144.webm") {
        colour.see(&chunk, &mut stream);
    }
    let mut wanted = Wanted::default();
    wanted.take("--tonemap", "sdr");
    let p = stream.process(&wanted).unwrap().unwrap();
    let Colour::ToneMap { light: given, .. } = p.colour else {
        panic!("not tone-mapped: {:?}", p.colour);
    };
    assert_eq!(given, light);
    assert_eq!(given.range(203.0), [0.005, 400.0]);
    // Other codecs' light comes from their own units, not the container.
    assert_eq!(said.stream(Codec::H265).light, Light::default());
    // Without mastering metadata, nothing is said.
    let plain = container_of("vp9-pq-256x144.webm");
    assert_eq!(plain.light, Light::default());
    assert_eq!(plain.stream(Codec::Vp9).light.range(203.0), [0.0, 1000.0]);
}

#[test]
fn takes_only_the_containers_own_colour() {
    // The MP4 copy has no `colr`, though the probe gives its frame's range.
    assert_eq!(container_of("vp9-altref-256x144.mp4"), Container::default());
    let webm = container_of("vp9-bt709-full-256x144.webm");
    let full = pieria_probe::Colour {
        full_range: Some(true),
        ..container(1, 1, 1)
    };
    assert_eq!(webm.colour, Some(full));
}

#[test]
fn takes_matroskas_bit_depth_and_passes_over_a_max_cll_of_0() {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/files/vp9-pq-mastering-256x144.webm");
    let file = std::fs::File::open(path).unwrap();
    let mkv = pieria_mkv::read(&file, &Limits::default()).unwrap();
    let mut track = mkv.tracks[0].clone();
    let described = track.video.as_mut().unwrap().colour.as_mut().unwrap();
    described.bits_per_channel = 10;
    described.max_cll = Some(0);
    let said = Container::of_track(&track);
    assert_eq!(said.bit_depth, Some(10));
    assert_eq!(said.light.max_cll, None);
    assert_eq!(said.light.mastering_peak, Some(1000.0));
}

/// The sample description of `crates/pieria-cli/tests/files/NAME`, an MP4 file.
fn entry_of(name: &str) -> pieria_mp4::Entry {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name);
    let file = std::fs::File::open(path).unwrap();
    let mut movie = pieria_mp4::read(&file, &Limits::default()).unwrap();
    movie.tracks[0].entries.remove(0)
}

#[test]
fn takes_mp4s_colour_and_light_as_matroskas() {
    // The MP4 copy says in `colr`, `mdcv` and `clli` what the WebM file's Colour element does.
    let webm = container_of("vp9-pq-mastering-256x144.webm");
    assert_eq!(container_of("vp9-pq-mastering-256x144.mp4"), webm);
    assert_eq!(webm.light.max_cll, Some(400.0));
    // Full range is `vpcC`'s.
    assert_eq!(
        container_of("vp9-bt709-full-colr-256x144.mp4"),
        container_of("vp9-bt709-full-256x144.webm")
    );
    // Without `colr`, `vpcC` says the same.
    let mut entry = entry_of("vp9-pq-mastering-256x144.mp4");
    entry.extra.retain(|a| &a.kind.bytes() != b"colr");
    assert_eq!(Container::of_entry(&entry), webm);
    // Without either, there's no transfer to tone-map from.
    entry.extra.retain(|a| &a.kind.bytes() != b"vpcC");
    assert_eq!(Container::of_entry(&entry).colour, None);
}

#[test]
fn takes_the_first_light_that_reads() {
    let mut entry = entry_of("vp9-pq-mastering-256x144.mp4");
    let kind = entry.extra[0].kind;
    let atom = |name: &[u8; 4], data: Vec<u8>| {
        let mut kind = kind;
        kind.0 = *name;
        pieria_mp4::ExtraAtom { kind, data }
    };
    // A display of 0 to 4000 cd/m2 and a MaxCLL of 777.
    let mut smdm = vec![0; 20];
    smdm.extend((4000u32 * 256).to_be_bytes());
    smdm.extend([0; 4]);
    let coll = vec![0, 0, 0, 0, 0x03, 0x09, 0, 55];
    let other = Light {
        mastering_peak: Some(4000.0),
        mastering_black: Some(0.0),
        max_cll: Some(777.0),
    };
    let own = Container::of_entry(&entry).light;
    // After `mdcv` and `clli`, they add nothing; before them, they're taken, as ffprobe does.
    let added = [atom(b"SmDm", smdm.clone()), atom(b"CoLL", coll)];
    entry.extra.extend(added.clone());
    assert_eq!(Container::of_entry(&entry).light, own);
    entry.extra.splice(0..0, added);
    assert_eq!(Container::of_entry(&entry).light, other);
    // One cut short is passed over.
    entry.extra[0].data.truncate(27);
    entry.extra[1].data.truncate(7);
    assert_eq!(Container::of_entry(&entry).light, own);
}
