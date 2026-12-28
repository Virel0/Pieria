//! Decoding whole streams: ffmpeg's encodes, and streams of field pictures, dual-prime and
//! 16 × 8 prediction the test writer makes ([`crate::synth`]), each compared with what ffmpeg's
//! decoder made of it (`tests/files/make.sh`).

use pieria_core::{Limits, Threads};

use crate::headers::Structure;
use crate::synth::{Kind, Pic, Stream};
use crate::{Decoder, Picture, decode_threaded};

/// A test file's bytes.
fn file(name: &str) -> Vec<u8> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name);
    std::fs::read(path).unwrap()
}

/// Adler-32 of `data` from 0, as ffmpeg's `framecrc` checksums each frame.
fn adler(data: &[u8], (mut a, mut b): (u32, u32)) -> (u32, u32) {
    for &x in data {
        a = (a + u32::from(x)) % 65521;
        b = (b + a) % 65521;
    }
    (a, b)
}

/// Each frame's size and checksum, as `framecrc` gives them.
fn checksum(p: &Picture<'_>) -> (usize, u32) {
    let mut sum = (0, 0);
    let mut size = 0;
    for plane in 0..3 {
        for line in p.lines(plane) {
            sum = adler(line, sum);
            size += line.len();
        }
    }
    (size, sum.1 << 16 | sum.0)
}

/// Decodes `data` in pieces of `piece` bytes on `d`, giving each frame's checksum.
fn decode(d: &mut Decoder, data: &[u8], piece: usize) -> Vec<(usize, u32)> {
    let mut sums = Vec::new();
    for chunk in data.chunks(piece) {
        d.push(chunk, &mut |p| sums.push(checksum(p))).unwrap();
    }
    d.finish(&mut |p| sums.push(checksum(p))).unwrap();
    sums
}

/// What ffmpeg's decoder made of test file `name`: each frame's size and checksum.
fn ffmpeg(name: &str) -> Vec<(usize, u32)> {
    String::from_utf8(file(&format!("{name}.crc")))
        .unwrap()
        .lines()
        .map(|l| {
            let f: Vec<&str> = l.split(',').map(str::trim).collect();
            (
                f[4].parse().unwrap(),
                u32::from_str_radix(f[5].trim_start_matches("0x"), 16).unwrap(),
            )
        })
        .collect()
}

#[test]
fn decodes_every_test_file_as_ffmpeg_does() {
    for name in [
        "progressive",
        "interlaced",
        "alternate",
        "yuv422",
        "odd",
        "odd-49x37",
        "fields",
        "fields-422",
        "mpeg1",
        "mpeg1-escapes",
        "mpeg1-slices",
    ] {
        let data = file(&format!("{name}.m2v"));
        let want = ffmpeg(name);
        // Pieces of every size cut the start codes and slices anywhere.
        for piece in [1, 7, 1000, data.len()] {
            let got = decode(&mut Decoder::new(Limits::default()), &data, piece);
            assert_eq!(got, want, "{name} in pieces of {piece}");
        }
        for threads in [2, 5] {
            let got = decode_threaded(Threads::new(threads), Limits::default(), |d| {
                decode(d, &data, 4096)
            })
            .unwrap();
            assert_eq!(got, want, "{name} on {threads} threads");
        }
    }
}

/// The pictures of a test stream of field and frame pictures, in coded order: frames as two
/// field pictures (I then P; P then P; B then B), frame pictures among them, both field orders.
fn scenario() -> Vec<Pic> {
    let pic = |kind, structure, tr, top_field_first| Pic {
        kind,
        structure,
        temporal_reference: tr,
        top_field_first,
        after_i: false,
        concealment: false,
    };
    let (t, b, f) = (Structure::Top, Structure::Bottom, Structure::Frame);
    let mut i_top = pic(Kind::I, t, 0, true);
    i_top.concealment = true;
    let mut p_after_i = pic(Kind::P, b, 0, true);
    p_after_i.after_i = true;
    vec![
        i_top,
        p_after_i,
        pic(Kind::P, t, 3, true),
        pic(Kind::P, b, 3, true),
        pic(Kind::B, t, 1, true),
        pic(Kind::B, b, 1, true),
        pic(Kind::B, f, 2, true),
        pic(Kind::P, f, 6, true),
        pic(Kind::B, b, 4, false),
        pic(Kind::B, t, 4, false),
        pic(Kind::B, f, 5, false),
        pic(Kind::P, b, 9, false),
        pic(Kind::P, t, 9, false),
        pic(Kind::B, f, 7, true),
        pic(Kind::B, t, 8, true),
        pic(Kind::B, b, 8, true),
    ]
}

/// A test stream from `seed`: 6 × 4 macroblocks (96 × 64), 4:2:0 or 4:2:2.
pub(crate) fn synthetic(seed: u64, four22: bool) -> Vec<u8> {
    let mut s = Stream::new(seed, 6, 4, four22);
    s.sequence();
    for pic in scenario() {
        s.picture(pic);
    }
    s.w.start(0xB7);
    s.w.data
}

/// `data` with every sequence header's size set to 49 × 37: ffmpeg's encoder makes only even
/// sizes, and this one keeps the coded size of the 50 × 38 encode.
fn odd_size(mut data: Vec<u8>) -> Vec<u8> {
    let starts: Vec<usize> = data
        .windows(4)
        .enumerate()
        .filter(|(_, w)| *w == [0, 0, 1, 0xB3])
        .map(|(i, _)| i + 4)
        .collect();
    for at in starts {
        data[at..at + 3].copy_from_slice(&[49 >> 4, (49 & 15) << 4, 37]);
    }
    data
}

#[test]
#[ignore = "writes the test writer's streams into tests/files, for make.sh"]
fn write_synthetic_streams() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    std::fs::write(dir.join("fields.m2v"), synthetic(1, false)).unwrap();
    std::fs::write(dir.join("fields-422.m2v"), synthetic(2, true)).unwrap();
    std::fs::write(dir.join("mpeg1-slices.m2v"), mpeg1_stream(3)).unwrap();
    std::fs::write(dir.join("odd-49x37.m2v"), odd_size(file("odd.m2v"))).unwrap();
}

#[test]
#[ignore = "writes many test writer streams to a folder named by MPEG2_SYNTH_DIR"]
fn write_many() {
    let dir = std::path::PathBuf::from(std::env::var("MPEG2_SYNTH_DIR").unwrap());
    for seed in 0..40u64 {
        let mut s = Stream::new(seed, 12, 8, seed % 2 == 1);
        s.sequence();
        for pic in scenario() {
            s.picture(pic);
        }
        s.w.start(0xB7);
        std::fs::write(dir.join(format!("s{seed}.m2v")), s.w.data).unwrap();
    }
}

/// The sequence and picture headers of test file `name`, up to its first slice.
fn headers_of(name: &str) -> Vec<u8> {
    let data = file(name);
    let first = data
        .windows(4)
        .position(|w| w[..3] == [0, 0, 1] && (1..=0xAF).contains(&w[3]))
        .unwrap();
    data[..first].to_vec()
}

#[test]
fn keeps_no_more_slices_than_a_picture_has_macroblocks() {
    // 64 × 48: 12 macroblocks, so 12 slices at most; 10,000 empty ones follow.
    let mut data = headers_of("progressive.m2v");
    for _ in 0..10_000 {
        data.extend_from_slice(&[0, 0, 1, 1]);
    }
    let mut d = Decoder::new(Limits::default());
    d.push(&data, &mut |_| {}).unwrap();
    let held = d.pending.as_ref().map_or(0, |p| p.slices.len());
    assert!(held <= 12, "{held} slices held");
    // The last slice waits for the next start code, or the stream's end.
    assert_eq!(d.stats().damaged_slices, 10_000 - 1 - held as u64);
}

#[test]
fn gives_out_the_last_frame_of_a_sequence_another_size_follows() {
    // 9 frames at 49 × 37, then 9 at 64 × 48: every frame comes out, each its own size.
    let mut data = file("odd-49x37.m2v");
    data.extend(file("progressive.m2v"));
    let mut sizes = Vec::new();
    let mut d = Decoder::new(Limits::default());
    d.push(&data, &mut |p| sizes.push(p.size(0))).unwrap();
    d.finish(&mut |p| sizes.push(p.size(0))).unwrap();
    assert_eq!(sizes.len(), 18);
    assert!(sizes[..9].iter().all(|&s| s == (49, 37)));
    assert!(sizes[9..].iter().all(|&s| s == (64, 48)));
}

#[test]
fn passes_over_field_pictures_in_a_progressive_sequence() {
    // The field-picture stream with its sequence extension's progressive_sequence set.
    let mut data = file("fields.m2v");
    let at = data.windows(4).position(|w| w == [0, 0, 1, 0xB5]).unwrap() + 5;
    data[at] |= 0x08;
    let mut d = Decoder::new(Limits::default());
    let mut frames = 0;
    d.push(&data, &mut |_| frames += 1).unwrap();
    d.finish(&mut |_| frames += 1).unwrap();
    assert!(d.sequence().unwrap().progressive);
    assert_eq!((d.stats().pictures, d.stats().skipped, frames), (0, 16, 0));
}

#[test]
fn a_worker_that_stops_ends_the_decode_with_a_thread_error() {
    let data = file("interlaced.m2v");
    let (sent, got) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let result = decode_threaded(Threads::new(2), Limits::default(), |d| {
            if let Some(w) = d.workers.as_mut() {
                w.panic_next = true;
            }
            d.push(&data, &mut |_| {})
                .and_then(|()| d.finish(&mut |_| {}))
        });
        sent.send(result).unwrap();
    });
    let result = got
        .recv_timeout(std::time::Duration::from_secs(30))
        .expect("the decode hung");
    assert_eq!(result, Ok(Err(pieria_core::Error::Thread)));
}

/// With workers, a finished frame waits for the next picture: it comes out all the same before a
/// sequence of another size, and before the stream fails.
#[test]
fn frames_that_wait_for_a_picture_come_out_before_a_new_size_and_before_an_error() {
    // MPEG-1's sequence header, without an extension, then a picture.
    let mpeg1 = [&[0, 0, 1, 0xB3][..], &[0x04; 8], &[0, 0, 1, 0, 0, 8, 0, 0]].concat();
    let whole = [
        file("odd-49x37.m2v"),
        file("progressive.m2v"),
        mpeg1,
        vec![0, 0, 1],
    ]
    .concat();
    let run = |d: &mut Decoder| {
        let mut got = Vec::new();
        let mut each = |p: &Picture<'_>| got.push((p.size(0), checksum(p)));
        let ended = d.push(&whole, &mut each);
        (got, ended, d.stats())
    };
    let one = run(&mut Decoder::new(Limits::default()));
    let sizes: Vec<_> = one.0.iter().map(|f| f.0).collect();
    assert!(sizes.contains(&(49, 37)) && sizes.last() == Some(&(64, 48)));
    assert!(one.1.is_err());
    for threads in [2, 5] {
        let got = decode_threaded(Threads::new(threads), Limits::default(), run).unwrap();
        assert_eq!(got, one, "on {threads} threads");
    }
}

/// Splits `data` into its pictures, each from its picture header, or from the sequence or group
/// header before it.
fn pictures(data: &[u8]) -> Vec<&[u8]> {
    let mut starts: Vec<usize> = Vec::new();
    let mut open = false;
    for (at, w) in data.windows(4).enumerate() {
        let header = matches!(w, [0, 0, 1, 0xB3 | 0xB8]);
        let picture = *w == [0, 0, 1, 0];
        if (header || picture) && !open {
            starts.push(at);
        }
        open = header || (open && !picture);
    }
    let ends = starts.iter().skip(1).copied().chain([data.len()]);
    starts.iter().zip(ends).map(|(&s, e)| &data[s..e]).collect()
}

/// The tags of the frames decoded from `pictures`, each pushed in `piece`-byte pieces under its
/// own number.
fn tags(pictures: &[&[u8]], piece: usize) -> Vec<Option<u64>> {
    let mut d = Decoder::new(Limits::default());
    let mut got = Vec::new();
    for (n, p) in (0..).zip(pictures) {
        d.set_tag(Some(n));
        for bytes in p.chunks(piece) {
            d.push(bytes, &mut |p| got.push(p.tag)).unwrap();
        }
    }
    d.finish(&mut |p| got.push(p.tag)).unwrap();
    got
}

/// Where in `picture` the bytes after its first `code` start.
fn after(picture: &[u8], code: [u8; 4]) -> usize {
    picture.windows(4).position(|w| w == code).unwrap() + 4
}

#[test]
fn frames_carry_the_tag_of_the_bytes_their_picture_came_in() {
    let data = file("progressive.m2v");
    let pictures = pictures(&data);
    // The order they're shown in: by group, then by temporal reference (6.3.9).
    let mut shown: Vec<(usize, u16, u64)> = Vec::new();
    let mut group = 0;
    for (n, p) in (0..).zip(&pictures) {
        let at = after(p, [0, 0, 1, 0]);
        let reference = u16::from(p[at]) << 2 | u16::from(p[at + 1] >> 6);
        group += usize::from(p.windows(4).any(|w| w == [0, 0, 1, 0xB8]));
        shown.push((group, reference, n));
    }
    assert!(!shown.is_sorted(), "a stream with B-pictures");
    shown.sort_unstable();
    let want: Vec<Option<u64>> = shown.iter().map(|&(_, _, n)| Some(n)).collect();
    for piece in [1, 5, usize::MAX] {
        assert_eq!(tags(&pictures, piece), want, "pieces of {piece}");
    }
}

#[test]
fn a_frame_of_two_fields_carries_the_first_ones_tag() {
    let data = file("fields.m2v");
    let pictures = pictures(&data);
    // `picture_structure` (6.3.10): 3 is a frame, 1 and 2 are fields, a pair to a frame.
    let mut firsts = Vec::new();
    let mut second = false;
    for (n, p) in (0..).zip(&pictures) {
        let field = p[after(p, [0, 0, 1, 0xB5]) + 2] & 3 != 3;
        if !(field && second) {
            firsts.push(Some(n));
        }
        second = field && !second;
    }
    assert!(firsts.len() < pictures.len(), "a stream with fields");
    for piece in [1, usize::MAX] {
        let mut got = tags(&pictures, piece);
        got.sort_unstable();
        assert_eq!(got, firsts, "pieces of {piece}");
    }
}

#[test]
fn a_long_stream_pushed_a_picture_at_a_time_stays_within_the_limits() {
    let data = file("progressive.m2v");
    let pictures = pictures(&data);
    // Room for a frame and for each picture, not for the whole stream many times over.
    let limits = Limits {
        max_allocation: 64 << 10,
        ..Limits::default()
    };
    let mut d = Decoder::new(limits);
    let mut frames = 0;
    let times = 1 + (128 << 10) / data.len();
    for _ in 0..times {
        for p in &pictures {
            d.push(p, &mut |_| frames += 1).unwrap();
        }
    }
    d.finish(&mut |_| frames += 1).unwrap();
    assert_eq!(frames, times * pictures.len());
}

/// MPEG-1 test streams of the kinds of picture there are, by seed.
fn mpeg1_stream(seed: u64) -> Vec<u8> {
    use Kind::{B, I, P};
    let mut s = Stream::new(seed, 5, 4, false);
    s.mpeg1(&[
        (I, 0),
        (P, 3),
        (B, 1),
        (B, 2),
        (P, 4),
        (I, 6),
        (B, 5),
        (P, 7),
    ]);
    s.w.start(0xB7);
    s.w.data
}

#[test]
#[ignore = "writes MPEG-1 test writer streams to a folder named by MPEG2_SYNTH_DIR"]
fn write_many_mpeg1() {
    let dir = std::env::var("MPEG2_SYNTH_DIR").unwrap();
    for seed in 0..200 {
        std::fs::write(format!("{dir}/s{seed}.m1v"), mpeg1_stream(seed)).unwrap();
    }
}
