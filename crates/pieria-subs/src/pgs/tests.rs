use super::*;

/// A rectangle's place, size and forced flag.
type Place = (u32, u32, u32, u32, bool);

/// The packets of a `.sup` file: each segment with its `PG` header taken off, at its time.
pub(crate) fn sup_packets(data: &[u8]) -> Vec<(i64, Vec<u8>)> {
    let mut packets = Vec::new();
    let mut rest = data;
    while !rest.is_empty() {
        assert_eq!(&rest[..2], b"PG");
        let pts = i64::from(u32::from_be_bytes(rest[2..6].try_into().unwrap()));
        let size = usize::from(u16::from_be_bytes([rest[11], rest[12]]));
        packets.push((pts * 100_000 / 9, rest[10..13 + size].to_vec()));
        rest = &rest[13 + size..];
    }
    packets
}

fn decode_file(name: &str) -> Vec<Picture> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name);
    let mut pgs = Pgs::new(Limits::default());
    let mut pictures = Vec::new();
    for (pts_ns, data) in sup_packets(&std::fs::read(path).unwrap()) {
        let packet = Packet {
            pts_ns,
            duration_ns: None,
            data: &data,
        };
        pictures.extend(pgs.decode(&packet).unwrap());
    }
    pictures
}

/// The colour at `x`, `y` on the picture's frame.
fn at(picture: &Picture, x: usize, y: usize) -> [u8; 4] {
    let frame = picture.frame(&Limits::default()).unwrap();
    let i = (y * picture.width as usize + x) * 4;
    frame[i..i + 4].try_into().unwrap()
}

/// Times, places and colours as ffmpeg's decoder gave them for the same stream; the frames
/// matched ffmpeg's pixel for pixel, but for the cropped one.
#[test]
fn decodes_display_sets_as_ffmpeg_does() {
    let pictures = decode_file("pgs.sup");
    let starts: Vec<i64> = pictures.iter().map(|p| p.start_ns / 1_000_000).collect();
    assert_eq!(starts, [1000, 2500, 3500, 4500, 6000, 7000]);
    assert!(pictures.iter().all(|p| p.end_ns.is_none()));
    assert!(pictures.iter().all(|p| (p.width, p.height) == (1920, 1080)));
    let places: Vec<Vec<Place>> = pictures
        .iter()
        .map(|p| {
            p.rects
                .iter()
                .map(|r| (r.x, r.y, r.width, r.height, r.forced))
                .collect()
        })
        .collect();
    assert_eq!(
        places,
        [
            vec![(100, 900, 200, 40, false), (1500, 100, 120, 30, true)],
            vec![(100, 900, 200, 40, false), (1500, 100, 120, 30, true)],
            vec![(100, 900, 120, 25, false)],
            vec![],
            vec![(100, 900, 90, 20, false)],
            vec![],
        ]
    );
    let first = &pictures[0];
    assert_eq!(at(first, 100, 902), [255, 24, 0, 255]);
    assert_eq!(at(first, 299, 902), [71, 121, 255, 255]);
    assert_eq!(at(first, 1500, 102), [0, 0, 0, 255]);
    assert_eq!(at(first, 1619, 102), [255, 24, 0, 255]);
    assert_eq!(at(first, 100, 900), [0, 0, 0, 0]);
    // The palette update changes entries 2 and 7 and keeps the others.
    let updated = &pictures[1];
    assert_eq!(at(updated, 100, 902), [255, 24, 0, 255]);
    assert_eq!(at(updated, 299, 902), [145, 0, 0, 255]);
    assert_eq!(at(updated, 101, 902), [246, 151, 255, 64]);
    // The acquisition point's new version of the object, in the first palette again.
    let replaced = &pictures[4];
    assert_eq!(at(replaced, 102, 902), [0, 0, 0, 255]);
    assert_eq!(at(replaced, 189, 902), [71, 121, 255, 255]);
}

/// The cropped object shows the part of the object 20 pixels in from its left and 5 down, at
/// the composition's position. ffmpeg ignores the cropping and shows the whole object.
#[test]
fn crops_objects_in_their_own_coordinates() {
    let pictures = decode_file("pgs.sup");
    let whole = &pictures[0].rects[0];
    let cropped = &pictures[2].rects[0];
    for row in 0..25 {
        let from = (row + 5) * 200 + 20;
        assert_eq!(
            cropped.pixels[row * 120..(row + 1) * 120],
            whole.pixels[from..from + 120]
        );
    }
}

/// A display set split over packets, as Matroska may store one segment a block, gives the same
/// picture, at the time of the packet with its composition.
#[test]
fn reads_segments_one_packet_each() {
    let data =
        std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files/pgs.sup"))
            .unwrap();
    let mut pgs = Pgs::new(Limits::default());
    let mut pictures = Vec::new();
    for (i, (pts_ns, segment)) in sup_packets(&data).into_iter().enumerate() {
        let packet = Packet {
            pts_ns: pts_ns + i as i64,
            duration_ns: Some(500_000_000),
            data: &segment,
        };
        pictures.extend(pgs.decode(&packet).unwrap());
    }
    assert_eq!(pictures.len(), 6);
    assert_eq!(pictures[0].start_ns, 1_000_000_000);
    assert_eq!(pictures[0].end_ns, Some(1_500_000_000));
    assert_eq!(pictures[0].rects, decode_file("pgs.sup")[0].rects);
}

fn segment(kind: u8, body: &[u8]) -> Vec<u8> {
    let mut out = vec![kind];
    out.extend_from_slice(&(body.len() as u16).to_be_bytes());
    out.extend_from_slice(body);
    out
}

fn decode_one(data: &[u8], limits: Limits) -> Result<Vec<Picture>, Error> {
    Pgs::new(limits).decode(&Packet {
        pts_ns: 0,
        duration_ns: None,
        data,
    })
}

const EPOCH_WITH_ONE_OBJECT: [u8; 19] = [
    0, 64, 0, 32, 0x10, 0, 0, 0x80, 0, 0, 1, 0, 7, 0, 0, 0, 1, 0, 2,
];

#[test]
fn refuses_broken_segments_and_objects_past_the_limits() {
    let pcs = segment(0x16, &EPOCH_WITH_ONE_OBJECT);
    // An object 16000 × 16000 pixels: more than one allocation may take.
    let big = segment(
        0x15,
        &[0, 7, 0, 0xC0, 0, 0, 6, 0x3E, 0x80, 0x3E, 0x80, 0, 0],
    );
    let data = [pcs.clone(), big, segment(0x80, &[])].concat();
    let tight = Limits {
        max_allocation: 1 << 20,
        ..Limits::default()
    };
    assert!(matches!(
        decode_one(&data, tight),
        Err(Error::TooLarge { .. })
    ));
    // A segment cut short, a composition cut short, and pieces longer than the object.
    assert!(decode_one(&[0x16, 0, 9, 0], Limits::default()).is_err());
    assert!(decode_one(&segment(0x16, &[0; 5]), Limits::default()).is_err());
    let long = segment(0x15, &[0, 7, 0, 0xC0, 0, 0, 5, 0, 1, 0, 1, 1, 0, 0]);
    assert!(decode_one(&[pcs, long].concat(), Limits::default()).is_err());
}

#[test]
fn skips_objects_it_does_not_hold() {
    // The composition places object 7, which never comes: the picture shows nothing.
    let data = [segment(0x16, &EPOCH_WITH_ONE_OBJECT), segment(0x80, &[])].concat();
    let pictures = decode_one(&data, Limits::default()).unwrap();
    assert_eq!(pictures.len(), 1);
    assert!(pictures[0].rects.is_empty());
    assert_eq!((pictures[0].width, pictures[0].height), (64, 32));
}

/// Object 7: 100 × 100 pixels of colour 0, a line end per line.
fn object_segment() -> Vec<u8> {
    let mut ods = vec![0, 7, 0, 0xC0, 0, 0, 0, 0, 100, 0, 100];
    ods.extend(std::iter::repeat_n([0, 0], 100).flatten());
    let length = (ods.len() - 7) as u32;
    ods[4..7].copy_from_slice(&length.to_be_bytes()[1..]);
    segment(0x15, &ods)
}

/// A composition placing object 7 `count` times.
fn composition_segment(count: u8) -> Vec<u8> {
    let mut pcs = vec![0, 64, 0, 32, 0x10, 0, 0, 0x80, 0, 0, count];
    for _ in 0..count {
        pcs.extend_from_slice(&[0, 7, 0, 0, 0, 1, 0, 2]);
    }
    segment(0x16, &pcs)
}

/// One object of 100 × 100 placed `count` times in one composition.
fn placed_many_times(count: u8) -> Vec<u8> {
    [
        composition_segment(count),
        object_segment(),
        segment(0x80, &[]),
    ]
    .concat()
}

#[test]
fn bounds_the_bytes_one_picture_takes() {
    // 255 placements of 10,000 pixels and a 1 KiB palette each: 2.8 MB, past 1 MiB.
    let tight = Limits {
        max_allocation: 1 << 20,
        ..Limits::default()
    };
    assert!(matches!(
        decode_one(&placed_many_times(255), tight),
        Err(Error::TooLarge { .. })
    ));
    // 50 placements, 0.55 MB, are fine.
    let pictures = decode_one(&placed_many_times(50), tight).unwrap();
    assert_eq!(pictures[0].rects.len(), 50);
}

#[test]
fn bounds_the_work_of_one_display_set() {
    // Object 7, 100 × 100, sent 120 times in one display set: 1.2 million pixels decoded, past
    // 1 MiB of work; 50 times is fine, and the work it took is reported.
    let tight = Limits {
        max_allocation: 1 << 20,
        ..Limits::default()
    };
    let sent = |times: usize| {
        [
            composition_segment(1),
            object_segment().repeat(times),
            segment(0x80, &[]),
        ]
        .concat()
    };
    assert!(matches!(
        decode_one(&sent(120), tight),
        Err(Error::TooLarge { .. })
    ));
    let mut pgs = Pgs::new(tight);
    let packet = sent(50);
    let pictures = pgs
        .decode(&Packet {
            pts_ns: 0,
            duration_ns: None,
            data: &packet,
        })
        .unwrap();
    assert_eq!(pictures.len(), 1);
    assert_eq!(pgs.peak_work(), 50 * 10_000 + 10_000);
}
