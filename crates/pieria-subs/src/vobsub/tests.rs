use std::ops::ControlFlow;

use super::*;
use crate::picture::TRANSPARENT;

fn path(name: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name)
}

/// The pictures of a Matroska file's VobSub track; each block's duration is passed on.
fn decode_mkv(name: &str) -> Vec<Picture> {
    let file = std::fs::File::open(path(name)).unwrap();
    let limits = Limits::default();
    let mkv = pieria_mkv::read(&file, &limits).unwrap();
    let track = &mkv.tracks[0];
    assert_eq!(track.codec_id, "S_VOBSUB");
    let mut decoder = VobSub::from_idx(&track.codec_private, limits);
    let mut pictures = Vec::new();
    pieria_mkv::each_frame(&file, &mkv, &[track.number], None, &limits, |f| {
        let packet = Packet {
            pts_ns: f.timestamp * 1_000_000,
            duration_ns: f.duration.map(|d| d as i64 * 1_000_000),
            data: &f.data,
        };
        pictures.extend(decoder.decode(&packet).unwrap());
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    pictures
}

fn at(picture: &Picture, x: usize, y: usize) -> [u8; 4] {
    let frame = picture.frame(&Limits::default()).unwrap();
    let i = (y * picture.width as usize + x) * 4;
    frame[i..i + 4].try_into().unwrap()
}

/// A rectangle's place, size and forced flag.
type Place = (u32, u32, u32, u32, bool);

/// Times in microseconds, places and forced flags.
fn summary(pictures: &[Picture]) -> Vec<(i64, Option<i64>, Vec<Place>)> {
    pictures
        .iter()
        .map(|p| {
            let rects = p
                .rects
                .iter()
                .map(|r| (r.x, r.y, r.width, r.height, r.forced))
                .collect();
            (p.start_ns / 1000, p.end_ns.map(|e| e / 1000), rects)
        })
        .collect()
}

/// Times, places and colours as ffmpeg's decoder gave them, its frames matching pixel for
/// pixel, but where the standard's description and ffmpeg part: the forced start after a delay
/// (ffmpeg starts it at once) and the unit never stopped (ffmpeg shows it for no time).
#[test]
fn decodes_sub_pictures_as_described() {
    let pictures = decode_mkv("vobsub.mkv");
    assert_eq!(
        summary(&pictures),
        [
            (1_000_000, Some(2_479_111), vec![(40, 400, 100, 20, false)]),
            (3_500_622, Some(5_275_555), vec![(200, 380, 300, 30, true)]),
            (6_000_000, Some(6_568_888), vec![(10, 10, 64, 16, false)]),
            (8_113_777, Some(9_024_000), vec![(500, 450, 130, 12, false)]),
            (10_000_000, None, vec![(300, 500, 80, 10, false)]),
        ]
    );
    assert!(pictures.iter().all(|p| (p.width, p.height) == (720, 576)));
    let [first, second, third, ..] = &pictures[..] else {
        panic!("too few pictures");
    };
    assert_eq!(at(first, 40, 401), TRANSPARENT);
    assert_eq!(at(first, 43, 401), [255, 255, 255, 255]);
    assert_eq!(at(first, 46, 401), [32, 32, 32, 255]);
    assert_eq!(at(first, 49, 401), [224, 48, 48, 255]);
    // Other palette entries, with contrasts of 8 and 4.
    assert_eq!(at(second, 204, 381), [224, 48, 48, 136]);
    assert_eq!(at(second, 208, 381), [128, 128, 128, 255]);
    assert_eq!(at(second, 212, 381), [240, 0, 240, 68]);
    // Runs to the lines' ends, with value 0 at a contrast of 3.
    assert_eq!(at(third, 10, 10), [255, 255, 255, 51]);
    assert_eq!(at(third, 15, 11), [240, 240, 0, 255]);
    assert_eq!(at(third, 20, 11), [170, 170, 170, 153]);
    assert_eq!(at(third, 73, 11), [255, 255, 255, 51]);
}

/// ffmpeg's encoder's units, in Matroska: started at once, stopped a unit's rounding before the
/// next, as ffprobe gives them, and forced where the PGS objects were.
#[test]
fn decodes_ffmpegs_encoder() {
    let pictures = decode_mkv("dvd.mkv");
    let times: Vec<(i64, Option<i64>)> = pictures
        .iter()
        .map(|p| {
            (
                p.start_ns / 1_000_000,
                p.end_ns.map(|e| (e - p.start_ns) / 1_000_000),
            )
        })
        .collect();
    assert_eq!(
        times,
        [
            (0, Some(1490)),
            (1500, Some(989)),
            (2500, Some(989)),
            (5000, Some(989))
        ]
    );
    assert_eq!(
        summary(&pictures)
            .iter()
            .map(|(_, _, r)| r.clone())
            .collect::<Vec<_>>(),
        [
            vec![(100, 100, 1520, 840, true)],
            vec![(100, 100, 1520, 840, true)],
            vec![(100, 900, 200, 40, false)],
            vec![(100, 900, 90, 20, false)],
        ]
    );
    assert_eq!((pictures[0].width, pictures[0].height), (1920, 1080));
}

/// MP4's palette is Y′CbCr in the decoder configuration, and the size the track's; ffmpeg's
/// colours there differ by at most one step, from its own conversion.
#[test]
fn decodes_mp4s_palette() {
    let file = std::fs::File::open(path("dvd.mp4")).unwrap();
    let limits = Limits::default();
    let movie = pieria_mp4::read(&file, &limits).unwrap();
    let track = &movie.tracks[0];
    let entry = &track.entries[0];
    assert_eq!(&entry.format.0, b"mp4s");
    // An `mp4s` entry's data after the common fields is its `esds` atom.
    let pieria_mp4::EntryKind::Other { data } = &entry.kind else {
        panic!("not a subtitle entry");
    };
    let size = u32::from_be_bytes(data[..4].try_into().unwrap()) as usize;
    assert_eq!(&data[4..8], b"esds");
    let esds = pieria_headers::esds::parse_esds(&data[8..size]).unwrap();
    assert_eq!(esds.object_type, 0xE0);
    let config = esds.decoder_specific_info.unwrap();
    let mut decoder = VobSub::from_mp4(&config, 1920, 1080, limits);
    assert_eq!(decoder.palette[1], [0, 0, 252, 255]);
    assert_eq!(decoder.palette[9], [126, 129, 253, 255]);
    let timescale = i64::from(track.timescale);
    let mut pictures = Vec::new();
    pieria_mp4::each_sample(&file, &movie, &[track.id], None, &limits, |s| {
        let packet = Packet {
            pts_ns: s.sample.presentation_time * 1_000_000_000 / timescale,
            duration_ns: Some(i64::from(s.duration) * 1_000_000_000 / timescale),
            data: &s.data,
        };
        pictures.extend(decoder.decode(&packet).unwrap());
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    assert_eq!(summary(&pictures), summary(&decode_mkv("dvd.mkv")));
}

/// A unit of one line, two pixels wide, with the given control sequences after its pixels.
fn unit(controls: &[u8]) -> Vec<u8> {
    let at = 6_u16;
    let mut data = vec![0, 0];
    data.extend_from_slice(&at.to_be_bytes());
    data.extend_from_slice(&[0x9D, 0]);
    data.extend_from_slice(controls);
    let size = data.len() as u16;
    data[..2].copy_from_slice(&size.to_be_bytes());
    data
}

fn decode_unit(data: &[u8], duration_ns: Option<i64>) -> Result<Vec<Picture>, Error> {
    VobSub::from_idx(b"size: 64x32\npalette: ff0000, 00ff00", Limits::default()).decode(&Packet {
        pts_ns: 1_000,
        duration_ns,
        data,
    })
}

#[test]
fn takes_the_containers_duration_without_a_stop() {
    // At 6: delay 0, next 6 (itself); start, colours, contrast, area 0..1 × 0..0, fields at 4.
    let controls = [
        0, 0, 0, 6, 0x01, 0x03, 0x00, 0x10, 0x04, 0x00, 0xF0, 0x05, 0x00, 0x00, 0x01, 0x00, 0x00,
        0x00, 0x06, 0, 4, 0, 4, 0xFF,
    ];
    let pictures = decode_unit(&unit(&controls), Some(500)).unwrap();
    assert_eq!(pictures[0].end_ns, Some(1_500));
    assert_eq!(pictures[0].rects[0].pixels, [1, 1]);
    assert_eq!(pictures[0].rects[0].palette[1], [0, 255, 0, 255]);
    assert_eq!(pictures[0].rects[0].palette[0], TRANSPARENT);
    assert_eq!((pictures[0].width, pictures[0].height), (64, 32));
    assert_eq!(decode_unit(&unit(&controls), None).unwrap()[0].end_ns, None);
    let mut decoder = VobSub::from_idx(b"", Limits::default());
    let data = unit(&controls);
    decoder
        .decode(&Packet {
            pts_ns: 0,
            duration_ns: None,
            data: &data,
        })
        .unwrap();
    assert_eq!(decoder.peak_work(), 2);
}

#[test]
fn refuses_broken_units() {
    // Never started: no picture.
    assert!(
        decode_unit(&unit(&[0, 0, 0, 6, 0xFF]), None)
            .unwrap()
            .is_empty()
    );
    // An unknown command, a sequence cut short, and a unit longer than its packet.
    assert!(decode_unit(&unit(&[0, 0, 0, 6, 0x09, 0xFF]), None).is_err());
    assert!(decode_unit(&unit(&[0, 0, 0, 6, 0x05, 1]), None).is_err());
    assert!(decode_unit(&[0, 40, 0, 4, 0], None).is_err());
    // A next sequence pointing back ends the reading instead of looping.
    let pictures = decode_unit(&unit(&[0, 0, 0, 2, 0x01, 0xFF]), None).unwrap();
    assert!(pictures[0].rects.is_empty());
}
