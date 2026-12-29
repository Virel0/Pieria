use std::fs::File as Open;

use super::*;

/// A P3 display with a D65 white, of 0.005 to 1000 cd/m2, as H.265 says it, green first.
const P3: Mastering = Mastering {
    primaries: [[13_250, 34_500], [7_500, 3_000], [34_000, 16_000]],
    white: [15_635, 16_450],
    max_luminance: 10_000_000,
    min_luminance: 50,
};

/// The same display as AV1 and `SmDm` say it, red first, chromaticities in 1/65536, the peak in
/// 1/256 cd/m2 and the black in 1/16384.
fn red_first() -> Vec<u8> {
    let points = [
        44_564_u16, 20_972, 17_367, 45_220, 9_830, 3_932, 20_493, 21_561,
    ];
    let mut bytes: Vec<u8> = points.iter().flat_map(|v| v.to_be_bytes()).collect();
    bytes.extend(256_000_u32.to_be_bytes());
    bytes.extend(82_u32.to_be_bytes());
    bytes
}

fn open(name: &str) -> Open {
    Open::open(format!("{}/tests/files/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

const CONTENT: ContentLight = ContentLight {
    max_cll: 400,
    max_fall: 100,
};

#[test]
fn containers_give_the_same_display() {
    let limits = Limits::default();
    let mkv = pieria_mkv::read(&open("vp9-pq-mastering-256x144.webm"), &limits).unwrap();
    let light = contained(&File::Matroska(&mkv), mkv.tracks[0].number);
    assert_eq!((light.mastering, light.content), (Some(P3), Some(CONTENT)));

    let mut movie = pieria_mp4::read(&open("vp9-pq-mastering-256x144.mp4"), &limits).unwrap();
    let id = u64::from(movie.tracks[0].id);
    let light = contained(&File::Mp4(&movie), id);
    assert_eq!((light.mastering, light.content), (Some(P3), Some(CONTENT)));

    // `SmDm` has red first.
    for atom in &mut movie.tracks[0].entries[0].extra {
        if &atom.kind.bytes() == b"mdcv" {
            atom.kind.0 = *b"SmDm";
            atom.data = [vec![0; 4], red_first()].concat();
        }
    }
    let light = contained(&File::Mp4(&movie), id);
    assert_eq!(light.mastering, Some(P3));
    assert_eq!(contained(&File::Mp4(&movie), id + 1), HdrLight::default());
}

#[test]
fn a_matroska_display_with_something_missing_is_left_out() {
    let limits = Limits::default();
    let mut mkv = pieria_mkv::read(&open("vp9-pq-mastering-256x144.webm"), &limits).unwrap();
    let id = mkv.tracks[0].number;
    let colour = mkv.tracks[0]
        .video
        .as_mut()
        .unwrap()
        .colour
        .as_mut()
        .unwrap();
    colour.mastering.as_mut().unwrap().white_y = None;
    colour.max_cll = None;
    let light = contained(&File::Matroska(&mkv), id);
    assert_eq!(light.mastering, None);
    let fall = ContentLight {
        max_cll: 0,
        max_fall: 100,
    };
    assert_eq!(light.content, Some(fall));
}

#[test]
fn av1s_display_is_turned_green_first() {
    // Metadata OBUs with their sizes: type 2, the display, and type 1, the content's light, each
    // with a trailing bit.
    let obu = |kind: u8, data: &[u8]| {
        let mut obu = vec![5 << 3 | 2, data.len() as u8 + 2, kind];
        obu.extend(data);
        obu.push(0x80);
        obu
    };
    let unit = [obu(2, &red_first()), obu(1, &[1, 144, 0, 100])].concat();
    let light = light(Codec::Av1, &unit);
    assert_eq!((light.mastering, light.content), (Some(P3), Some(CONTENT)));
}

#[test]
fn a_display_too_bright_to_say_is_left_out() {
    let bright = Mastering {
        max_luminance: 1 << 32,
        ..P3
    };
    assert_eq!(mastering(bright), None);
    assert_eq!(mastering(P3).unwrap().luminance, [10_000_000, 50]);
}
