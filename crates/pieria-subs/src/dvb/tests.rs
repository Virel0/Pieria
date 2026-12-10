use std::ops::ControlFlow;

use super::*;
use crate::picture::TRANSPARENT;

fn path(name: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name)
}

/// The pictures of a transport stream's DVB subtitles, on the pages its descriptor names.
fn decode_ts(name: &str) -> Vec<Picture> {
    let file = std::fs::File::open(path(name)).unwrap();
    let limits = Limits::default();
    let ts = pieria_ts::read(&file, &limits).unwrap();
    let stream = &ts.programs[0].streams[0];
    let subtitling = stream.descriptors.iter().find(|d| d.tag == 0x59).unwrap();
    let pages = Dvb::pages(&subtitling.data[4..]);
    let mut dvb = Dvb::new(pages, limits);
    let mut pictures = Vec::new();
    pieria_ts::each_payload(&file, &ts, stream.pid, &limits, |p| {
        let packet = Packet {
            pts_ns: p.pts.unwrap() as i64 * 100_000 / 9,
            duration_ns: None,
            data: &p.data,
        };
        pictures.extend(dvb.decode(&packet).unwrap());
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

fn places(picture: &Picture) -> Vec<(u32, u32, u32, u32)> {
    picture
        .rects
        .iter()
        .map(|r| (r.x, r.y, r.width, r.height))
        .collect()
}

/// Times and colours as ffmpeg's decoder gave them for the same stream, whose frames matched
/// ffmpeg's pixel for pixel: CLUT entries in both ranges, a redefined map table, the default
/// 2-, 4- and 8-bit CLUTs of a family with a definition, page updates and an epoch's time-out.
#[test]
fn decodes_as_ffmpeg_does() {
    let pictures = decode_ts("dvb.ts");
    let times: Vec<(i64, Option<i64>)> = pictures
        .iter()
        .map(|p| (p.start_ns / 1_000_000, p.end_ns.map(|e| e / 1_000_000)))
        .collect();
    assert_eq!(
        times,
        [
            (1000, Some(6000)),
            (2500, Some(7500)),
            (3500, Some(8500)),
            (5000, Some(10000)),
            (7000, Some(9000)),
            (12000, None),
        ]
    );
    assert!(pictures.iter().all(|p| (p.width, p.height) == (720, 576)));
    let first = &pictures[0];
    assert_eq!(
        places(first),
        [(40, 400, 200, 30), (300, 450, 280, 24), (500, 520, 130, 20)]
    );
    assert_eq!(at(first, 40, 400), [253, 2, 0, 191]);
    assert_eq!(at(first, 50, 404), [255, 255, 255, 255]);
    assert_eq!(at(first, 300, 450), TRANSPARENT);
    assert_eq!(at(first, 301, 450), [255, 0, 0, 63]);
    assert_eq!(at(first, 437, 450), [43, 0, 0, 255]);
    assert_eq!(at(first, 555, 450), [128, 128, 128, 255]);
    assert_eq!(at(first, 509, 522), [233, 215, 158, 255]);
    assert_eq!(places(&pictures[1]), [(100, 300, 280, 24)]);
    assert_eq!(at(&pictures[1], 101, 300), [255, 0, 0, 63]);
    // The changed entry 1, and the new object drawn over the region without filling it again.
    assert_eq!(at(&pictures[2], 50, 405), [201, 58, 0, 255]);
    assert_eq!(at(&pictures[2], 166, 415), [0, 0, 0, 255]);
    assert!(pictures[3].rects.is_empty());
    let defaults = &pictures[4];
    assert_eq!(at(defaults, 50, 100), TRANSPARENT);
    assert_eq!(at(defaults, 60, 100), [255, 0, 0, 255]);
    assert_eq!(at(defaults, 130, 100), [0, 0, 0, 255]);
    assert_eq!(at(defaults, 60, 200), [255, 255, 255, 255]);
    assert_eq!(at(defaults, 80, 200), [127, 127, 127, 255]);
}

/// ffmpeg's own encoder's stream, in Matroska with the pages in its CodecPrivate: the same
/// times and rectangles as ffmpeg's decoder gives, a clear page before each new one.
#[test]
fn decodes_ffmpegs_encoder_in_matroska() {
    let file = std::fs::File::open(path("dvb.mkv")).unwrap();
    let limits = Limits::default();
    let mkv = pieria_mkv::read(&file, &limits).unwrap();
    let track = &mkv.tracks[0];
    assert_eq!(track.codec_id, "S_DVBSUB");
    let mut dvb = Dvb::new(Dvb::pages(&track.codec_private), limits);
    let mut pictures = Vec::new();
    pieria_mkv::each_frame(&file, &mkv, &[track.number], None, &limits, |f| {
        let packet = Packet {
            pts_ns: f.timestamp * 1_000_000,
            duration_ns: None,
            data: &f.data,
        };
        pictures.extend(dvb.decode(&packet).unwrap());
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    let summary: Vec<(i64, usize)> = pictures
        .iter()
        .map(|p| (p.start_ns / 1_000_000, p.rects.len()))
        .collect();
    assert_eq!(
        summary,
        [
            (0, 2),
            (1500, 0),
            (1500, 2),
            (2500, 0),
            (2500, 1),
            (3500, 0),
            (5000, 1),
            (6000, 0)
        ]
    );
    assert!(
        pictures
            .iter()
            .all(|p| p.end_ns == Some(p.start_ns + 30_000_000_000))
    );
    assert_eq!(
        places(&pictures[0]),
        [(100, 900, 200, 40), (1500, 100, 120, 30)]
    );
    assert_eq!((pictures[0].width, pictures[0].height), (1920, 1080));
}

/// What ffmpeg's decoder doesn't do, from the standard: a window on an HD display, a filled
/// region without objects, a progressive object, the non-modifying colour, and 4- and 8-bit
/// codes reduced into a 2-bit region.
#[test]
fn decodes_the_rest_of_the_standard() {
    let pictures = decode_ts("dvb-hd.ts");
    assert_eq!(pictures.len(), 2);
    let first = &pictures[0];
    assert_eq!((first.width, first.height), (1920, 1080));
    assert_eq!(
        places(first),
        [
            (620, 430, 220, 14),
            (620, 500, 100, 10),
            (620, 550, 90, 8),
            (620, 600, 130, 20)
        ]
    );
    // The filled region shows its background, entry 0x20.
    let filled = &first.rects[1];
    assert!(filled.pixels.iter().all(|&p| p == 0x20));
    // The progressive object's entries are its pattern, (3x + 11y) mod 256.
    let progressive = &first.rects[2];
    for (i, &p) in progressive.pixels.iter().enumerate() {
        let (x, y) = (i % 90, i / 90);
        assert_eq!(usize::from(p), (x * 3 + y * 11) % 256);
    }
    // The 2-bit region: entry 1 leaves the background (2) as it is; 4-bit codes keep their
    // first bit and whether any other is set, 8-bit codes their first bit and whether any of the
    // next three is set.
    let small = &first.rects[3];
    let pixel = |x: usize, y: usize| small.pixels[(y + 2) * 130 + x + 4];
    assert_eq!(
        [pixel(0, 0), pixel(5, 0), pixel(10, 0), pixel(15, 0)],
        [0, 2, 2, 3]
    );
    for x in 0..120 {
        let kept = |entry: u8| if entry == 1 { 2 } else { entry };
        let four = ((x * 7) % 16) as u8;
        assert_eq!(
            pixel(x, 6),
            kept((four >> 3) << 1 | u8::from(four & 7 != 0))
        );
        let eight = ((x * 37) % 256) as u8;
        assert_eq!(
            pixel(x, 11),
            kept((eight >> 7) << 1 | u8::from(eight & 0x70 != 0))
        );
    }
    // Without a window the regions sit where the page puts them.
    assert_eq!(places(&pictures[1]), [(20, 30, 220, 14)]);
}

fn segment(kind: u8, page: u16, body: &[u8]) -> Vec<u8> {
    let mut out = vec![0x0F, kind];
    out.extend_from_slice(&page.to_be_bytes());
    out.extend_from_slice(&(body.len() as u16).to_be_bytes());
    out.extend_from_slice(body);
    out
}

fn decode_one(dvb: &mut Dvb, data: &[u8]) -> Result<Vec<Picture>, Error> {
    dvb.decode(&Packet {
        pts_ns: 0,
        duration_ns: None,
        data,
    })
}

/// A page with one 8-bit region of `width` × 2 on CLUT 0, showing object 1 at its corner.
fn page_with_region(width: u16, page: u16) -> Vec<u8> {
    let mut region = vec![0, 0x07];
    region.extend_from_slice(&width.to_be_bytes());
    region.extend_from_slice(&[0, 2, 0x6F, 0, 0, 0, 0, 1, 0, 0, 0, 0]);
    [
        segment(0x10, page, &[9, 0x08, 0, 0xFF, 0, 0, 0, 0]),
        segment(0x11, page, &region),
    ]
    .concat()
}

#[test]
fn reads_each_8_bit_code_form() {
    // Line 1: entry 5, a run of 3 of entry 7, a run of 2 of entry 0, the string's end; line 2:
    // the same, from the top field (the bottom field is empty).
    let line = [0x12, 0x05, 0x00, 0x83, 0x07, 0x00, 0x02, 0x00, 0x00, 0xF0];
    let mut object = vec![0, 1, 0x01, 0, line.len() as u8, 0, 0];
    object.extend_from_slice(&line);
    let data = [
        page_with_region(8, 1),
        segment(0x13, 1, &object),
        segment(0x80, 1, &[]),
    ]
    .concat();
    let mut dvb = Dvb::new(None, Limits::default());
    let pictures = decode_one(&mut dvb, &data).unwrap();
    assert_eq!(
        pictures[0].rects[0].pixels,
        [5, 7, 7, 7, 0, 0, 0, 0, 5, 7, 7, 7, 0, 0, 0, 0]
    );
    assert_eq!(pictures[0].end_ns, Some(9_000_000_000));
}

#[test]
fn reads_only_its_pages_and_refuses_broken_or_large_regions() {
    // Segments for page 2 are passed over by a decoder of page 1.
    let mut dvb = Dvb::new(Some((1, 1)), Limits::default());
    let other = [page_with_region(8, 2), segment(0x80, 2, &[])].concat();
    assert!(decode_one(&mut dvb, &other).unwrap().is_empty());
    let tight = Limits {
        max_allocation: 1000,
        ..Limits::default()
    };
    let large = page_with_region(600, 1);
    assert!(matches!(
        decode_one(&mut Dvb::new(None, tight), &large),
        Err(Error::TooLarge { .. })
    ));
    // A segment running past the packet's end, and a region segment cut short.
    let mut dvb = Dvb::new(None, Limits::default());
    assert!(decode_one(&mut dvb, &[0x0F, 0x10, 0, 1, 0, 9, 0]).is_err());
    assert!(decode_one(&mut dvb, &segment(0x11, 1, &[0, 7, 0])).is_err());
}

#[test]
fn reads_clut_entries_in_both_ranges() {
    let mut family = Family::default();
    // Entry 1 in the 8-bit table, full range; entry 2 in the 2- and 4-bit tables, the reduced
    // range (Y 0x3F, Cr 0x8, Cb 0x8, T 0x1 as top bits); entry 3 with Y 0, transparent.
    let body = [
        0, 0x0F, 1, 0x3F, 235, 128, 128, 0, 2, 0xDE, 0xFE, 0x21, 3, 0x3F, 0, 0, 0, 0,
    ];
    clut::define(&mut family, &body, 0).unwrap();
    assert_eq!(family.eight[1], [255, 255, 255, 255]);
    assert_eq!(family.two[2], [255, 255, 255, 191]);
    assert_eq!(family.four[2], family.two[2]);
    assert_eq!(family.eight[3], TRANSPARENT);
    assert_eq!(family.eight[2], Family::default().eight[2]);
}

/// A region composition: region 0, 8-bit, `width` × `height` on CLUT 0, with object 1 at each
/// of `places`.
fn region(width: u16, height: u16, places: &[(u16, u16)]) -> Vec<u8> {
    let mut body = vec![0, 0x07];
    body.extend_from_slice(&width.to_be_bytes());
    body.extend_from_slice(&height.to_be_bytes());
    body.extend_from_slice(&[0x6F, 0, 0, 0]);
    for &(x, y) in places {
        body.extend_from_slice(&[0, 1]);
        body.extend_from_slice(&x.to_be_bytes());
        body.extend_from_slice(&y.to_be_bytes());
    }
    segment(0x11, 1, &body)
}

/// A page composition in "mode change" state with a 9-second time-out, showing region 0 at
/// the top left `times` times.
fn page_showing(times: usize) -> Vec<u8> {
    let mut body = vec![9, 0x08];
    for _ in 0..times {
        body.extend_from_slice(&[0, 0xFF, 0, 0, 0, 0]);
    }
    segment(0x10, 1, &body)
}

/// Object 1: one line of 3 pixels of entry 5, from its top field alone.
fn small_object() -> Vec<u8> {
    let line = [0x12, 0x05, 0x05, 0x05, 0x00, 0x00, 0xF0];
    let mut object = vec![0, 1, 0x01, 0, line.len() as u8, 0, 0];
    object.extend_from_slice(&line);
    segment(0x13, 1, &object)
}

fn at_time(dvb: &mut Dvb, seconds: i64, data: &[u8]) -> Result<Vec<Picture>, Error> {
    dvb.decode(&Packet {
        pts_ns: seconds * 1_000_000_000,
        duration_ns: None,
        data,
    })
}

const ONE_MIB: Limits = Limits {
    max_allocation: 1 << 20,
    max_elements: 8_000_000,
    max_depth: 32,
};

#[test]
fn bounds_the_bytes_one_picture_takes() {
    // A 100 × 100 region shown 300 times: 3 MB of copies, past 1 MiB; 50 times is fine.
    let display_set = |times| {
        [
            page_showing(times),
            region(100, 100, &[]),
            segment(0x80, 1, &[]),
        ]
        .concat()
    };
    let mut dvb = Dvb::new(None, ONE_MIB);
    assert!(matches!(
        at_time(&mut dvb, 1, &display_set(300)),
        Err(Error::TooLarge { .. })
    ));
    let pictures = at_time(&mut dvb, 2, &display_set(50)).unwrap();
    assert_eq!(pictures[0].rects.len(), 50);
}

#[test]
fn bounds_the_work_of_placing_an_object() {
    // One small object placed 1,000 times in a 100 × 100 region: each placement covers the
    // region, 10 MB of work in all, past 1 MiB; 50 placements are fine.
    let places: Vec<(u16, u16)> = (0..1000).map(|i| (i % 100, i / 10)).collect();
    let display_set = |count: usize| {
        [
            page_showing(1),
            region(100, 100, &places[..count]),
            small_object(),
            segment(0x80, 1, &[]),
        ]
        .concat()
    };
    let mut dvb = Dvb::new(None, ONE_MIB);
    assert!(matches!(
        at_time(&mut dvb, 1, &display_set(1000)),
        Err(Error::TooLarge { .. })
    ));
    let pictures = at_time(&mut dvb, 2, &display_set(50)).unwrap();
    assert_eq!(pictures[0].rects[0].pixels[..3], [5, 5, 5]);
    // Each of the 50 placements walked the object's 6 runs (3 single pixels, the top field
    // repeated as the bottom) and covered the region.
    assert_eq!(dvb.peak_work(), 50 * (6 + 10_000));
}

#[test]
fn starts_after_a_refused_display_set_at_its_own_time() {
    let mut dvb = Dvb::new(None, Limits::default());
    // At 10 s, a page and then a region segment cut short: refused.
    let broken = [page_showing(1), segment(0x11, 1, &[0, 7, 0])].concat();
    assert!(at_time(&mut dvb, 10, &broken).is_err());
    let whole = [page_showing(1), region(8, 2, &[]), segment(0x80, 1, &[])].concat();
    let pictures = at_time(&mut dvb, 20, &whole).unwrap();
    assert_eq!(pictures[0].start_ns, 20_000_000_000);
}

#[test]
fn ends_a_display_set_without_an_end_segment_at_the_next_time() {
    let mut dvb = Dvb::new(None, Limits::default());
    let display_set = [page_showing(1), region(8, 2, &[])].concat();
    assert!(at_time(&mut dvb, 1, &display_set).unwrap().is_empty());
    // The page's next display set, at 3 s, completes the one at 1 s.
    let pictures = at_time(&mut dvb, 3, &display_set).unwrap();
    assert_eq!(pictures.len(), 1);
    assert_eq!(pictures[0].start_ns, 1_000_000_000);
    assert_eq!(pictures[0].end_ns, Some(10_000_000_000));
    // A later packet at the same time belongs to the same display set.
    assert!(at_time(&mut dvb, 3, &region(8, 2, &[])).unwrap().is_empty());
}

#[test]
fn paints_an_object_placed_twice_as_one_placed_once() {
    // A 4-bit region on the default CLUT; the object redefines the 2-to-4 map table, then has
    // a line of 2-bit codes 1, 2, 3 and 1 and a line of 4-bit entries 9 and 10.
    let region_body = vec![0, 0x07, 0, 8, 0, 4, 0x4B, 0, 0, 0];
    let line = [
        0x20,
        0x1F,
        0x5A,
        0x10,
        0b0110_1101,
        0,
        0xF0,
        0x11,
        0x9A,
        0,
        0xF0,
    ];
    let mut object = vec![0, 1, 0x01, 0, line.len() as u8, 0, 0];
    object.extend_from_slice(&line);
    let display_set = |places: &[(u8, u8)]| {
        let mut body = region_body.clone();
        for &(x, y) in places {
            body.extend_from_slice(&[0, 1, 0, x, 0, y]);
        }
        [
            page_showing(1),
            segment(0x11, 1, &body),
            segment(0x13, 1, &object),
            segment(0x80, 1, &[]),
        ]
        .concat()
    };
    let once = at_time(
        &mut Dvb::new(None, Limits::default()),
        1,
        &display_set(&[(0, 0)]),
    )
    .unwrap()[0]
        .rects[0]
        .pixels
        .clone();
    assert_eq!(once[..4], [0xF, 0x5, 0xA, 0xF]);
    // The bottom field repeats the top: rows 1 and 3 copy rows 0 and 2.
    assert_eq!(once[8..12], once[..4]);
    assert_eq!(once[16..18], [0x9, 0xA]);
    let twice = at_time(
        &mut Dvb::new(None, Limits::default()),
        1,
        &display_set(&[(0, 0), (4, 2)]),
    )
    .unwrap()[0]
        .rects[0]
        .pixels
        .clone();
    // The first copy as before, the second 4 pixels in and 2 lines down, cut at the bottom.
    for y in 0..4 {
        assert_eq!(twice[y * 8..y * 8 + 4], once[y * 8..y * 8 + 4]);
    }
    for y in 0..2 {
        assert_eq!(
            twice[(y + 2) * 8 + 4..(y + 2) * 8 + 8],
            once[y * 8..y * 8 + 4]
        );
    }
}
