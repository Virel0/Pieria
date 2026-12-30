//! Decoding whole streams: ffmpeg's and Xvid's encodes, and random streams of the test writer
//! ([`crate::synth`]), each compared with what ffmpeg's decoder made of it
//! (`tests/files/make.sh`).

use pieria_core::{Error, Limits, Threads};

use crate::synth::{Tools, stream};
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

/// The random streams' names, tools and seeds.
fn synthetic() -> Vec<(String, Tools, u64)> {
    let mut all = Vec::new();
    for (quarter, q) in [(false, "half"), (true, "quarter")] {
        for (interlaced, i) in [(false, ""), (true, "-fields")] {
            for (b, n) in [(false, ""), (true, "-b")] {
                let tools = Tools {
                    size: (80, 64),
                    quarter,
                    interlaced,
                    b,
                    packets: false,
                    promise: false,
                    sprite: None,
                };
                all.push((format!("{q}{i}{n}"), tools, 1));
            }
        }
    }
    for points in 0..4 {
        let tools = Tools {
            size: (80, 48),
            quarter: points == 3,
            interlaced: points == 1,
            b: points == 2,
            packets: false,
            promise: false,
            sprite: Some((points, points.max(1))),
        };
        all.push((format!("global-{points}"), tools, 1));
    }
    // With these seeds, macroblocks with four vectors start packets beside others of the same row, and
    // of the row before.
    for (name, interlaced, b, seed) in [
        ("apart", false, false, 1),
        ("apart-b", false, true, 14),
        ("apart-fields-b", true, true, 2),
    ] {
        let tools = Tools {
            size: (80, 64),
            quarter: false,
            interlaced,
            b,
            packets: true,
            promise: interlaced,
            sprite: None,
        };
        all.push((name.to_owned(), tools, seed));
    }
    all
}

/// Writes the random streams for `tests/files/make.sh`.
#[test]
#[ignore = "writes the test files"]
fn write_synthetic_streams() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    for (name, tools, seed) in synthetic() {
        std::fs::write(dir.join(format!("{name}.m4v")), stream(tools, seed)).unwrap();
    }
}

/// Writes many random streams to the folder `M4_OUT`, to compare more widely by hand.
#[test]
#[ignore = "writes many files"]
fn write_many() {
    let dir = std::path::PathBuf::from(std::env::var_os("M4_OUT").unwrap());
    for (name, tools, _) in synthetic() {
        for seed in 1..=25 {
            std::fs::write(dir.join(format!("{name}_{seed}.m4v")), stream(tools, seed)).unwrap();
        }
    }
}

/// The encodes, which hold what the random streams lack: coefficients of every size, prediction of
/// them, changes of quantiser, weights, the alternate scans, packets and packets in parts.
const ENCODES: [&str; 9] = [
    "simple",
    "advanced",
    "packets",
    "partitioned",
    "interlaced",
    "weighted",
    "matrices",
    "uneven",
    "xvid",
];

#[test]
fn decodes_every_test_file_as_ffmpeg_does() {
    let random = synthetic().into_iter().map(|(name, ..)| name);
    for name in ENCODES.map(String::from).into_iter().chain(random) {
        let data = file(&format!("{name}.m4v"));
        let want = ffmpeg(&name);
        // Pieces of every size cut the start codes and pictures anywhere.
        for piece in [1, 7, 1000, data.len()] {
            let mut d = Decoder::new(Limits::default());
            assert_eq!(
                decode(&mut d, &data, piece),
                want,
                "{name} in pieces of {piece}"
            );
            assert_eq!((d.stats().damaged, d.stats().concealed), (0, 0), "{name}");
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

#[test]
fn the_test_writer_still_writes_the_test_files() {
    for (name, tools, seed) in synthetic() {
        assert!(
            stream(tools, seed) == file(&format!("{name}.m4v")),
            "{name}"
        );
    }
}

/// The luma lines of each frame, cut to `width` by `height`.
fn luma(data: &[u8], width: usize, height: usize) -> Vec<Vec<u8>> {
    let mut frames = Vec::new();
    let mut keep = |p: &Picture<'_>| {
        let lines = p.lines(0).take(height);
        frames.push(lines.flat_map(|l| &l[..width]).copied().collect());
    };
    let mut d = Decoder::new(Limits::default());
    d.push(data, &mut keep).unwrap();
    d.finish(&mut keep).unwrap();
    frames
}

/// Vectors past the edge of a frame shown in part see what is coded there, not what is shown at the edge
/// going on: ffmpeg's decoder does otherwise, Apple's doesn't (`docs/observations/mpeg4-part2.md`).
#[test]
fn a_size_of_part_macroblocks_shows_part_of_the_same_pictures() {
    for (name, mut tools, seed) in synthetic() {
        // Global motion counts from the shown corners.
        if tools.sprite.is_none() {
            let whole = luma(&stream(tools, seed), 66, 50);
            tools.size = (66, 50);
            assert_eq!(luma(&stream(tools, seed), 66, 50), whole, "{name}");
        }
    }
}

#[test]
fn frames_carry_the_tag_and_time_of_their_picture_in_display_order() {
    let data = file("half-b.m4v");
    let starts: Vec<usize> = (0..data.len())
        .filter(|&i| data[i..].starts_with(&[0, 0, 1, 0xB6]))
        .collect();
    let mut frames = Vec::new();
    let mut d = Decoder::new(Limits::default());
    for (n, &start) in starts.iter().enumerate() {
        let start = if n == 0 { 0 } else { start };
        let end = starts.get(n + 1).copied().unwrap_or(data.len());
        d.set_tag(Some(n as u64));
        let out = &mut |p: &Picture<'_>| frames.push((p.tag.unwrap(), p.time));
        d.push(&data[start..end], out).unwrap();
        d.end_of_frame(out).unwrap();
    }
    d.finish(&mut |p| frames.push((p.tag.unwrap(), p.time)))
        .unwrap();
    // An I-picture, then groups of a P-picture and the two B-pictures shown before it.
    let tags = [0, 2, 3, 1, 5, 6, 4, 8, 9, 7, 11, 12, 10, 14, 15, 13];
    let want: Vec<_> = tags.into_iter().zip(1..).collect();
    assert_eq!(frames, want);
}

#[test]
fn an_empty_push_moves_no_tag() {
    let data = file("half.m4v");
    let second = (60..data.len()).find(|&i| data[i..].starts_with(&[0, 0, 1, 0xB6]));
    let mut tags = Vec::new();
    let mut d = Decoder::new(Limits::default());
    let out = &mut |p: &Picture<'_>| tags.push(p.tag);
    for (tag, bytes) in [
        (1, &data[..second.unwrap()]),
        (2, &[]),
        (3, &[]),
        (4, &data[second.unwrap()..]),
    ] {
        d.set_tag(Some(tag));
        d.push(bytes, out).unwrap();
    }
    d.finish(out).unwrap();
    assert_eq!(tags, [1, 4, 4, 4, 4, 4].map(Some));
}

#[test]
fn a_group_of_pictures_says_what_its_times_count_from() {
    let times = |data: &[u8]| {
        let mut times = Vec::new();
        let mut d = Decoder::new(Limits::default());
        d.push(data, &mut |p| times.push(p.time)).unwrap();
        d.finish(&mut |p| times.push(p.time)).unwrap();
        times
    };
    let mut data = file("simple.m4v");
    let plain = times(&data);
    let group = data.windows(4).position(|w| w == [0, 0, 1, 0xB3]).unwrap();
    // 1 hour, 2 minutes, 3 seconds, with a one before them; the two flags after stay.
    let bits: u32 = 1 << 15 | 2 << 9 | 1 << 8 | 3 << 2;
    let flags = data[group + 6] & 0x30;
    data[group + 4..group + 7].copy_from_slice(&(bits << 4).to_be_bytes()[1..]);
    data[group + 6] |= flags;
    let later: Vec<_> = plain[..6].iter().map(|t| t + 3723 * 25).collect();
    assert_eq!(times(&data)[..6], later);
}

#[test]
fn damage_is_counted_and_costs_no_frame() {
    for name in ["packets", "partitioned", "advanced"] {
        let whole = file(&format!("{name}.m4v"));
        let mut damaged = 0;
        for at in (60..whole.len()).step_by(37) {
            let mut data = whole.clone();
            data[at] ^= 0x55;
            let run = |d: &mut Decoder| {
                let mut sums = Vec::new();
                let pushed = d.push(&data, &mut |p| sums.push(checksum(p)));
                let ended = d.finish(&mut |p| sums.push(checksum(p)));
                (sums, pushed.is_ok() && ended.is_ok(), d.stats())
            };
            let one = run(&mut Decoder::new(Limits::default()));
            let three = decode_threaded(Threads::new(3), Limits::default(), run).unwrap();
            assert_eq!(one, three, "{name} with byte {at} changed");
            damaged += u32::from(one.2.damaged > 0);
        }
        assert!(damaged > 10, "{name}: {damaged}");
    }
}

/// The error a stream that starts with `data` ends with.
fn error(data: &[u8], limits: Limits) -> Error {
    let mut d = Decoder::new(limits);
    let pushed = d.push(data, &mut |_| ());
    pushed.and(d.finish(&mut |_| ())).unwrap_err()
}

#[test]
fn refuses_what_it_cannot_decode_and_what_is_too_large() {
    let data = file("half.m4v");
    // The layer's two bits that say whether its objects have a shape are the first after 26 others.
    let mut shaped = data.clone();
    shaped[7] ^= 0x10;
    let refused = error(&shaped, Limits::default());
    assert!(matches!(refused, Error::Unsupported { .. }), "{refused:?}");
    // The frames before it come out all the same, however many threads there are.
    let mut later = file("half-b.m4v");
    later.extend(shaped);
    for threads in 1..5 {
        let frames = decode_threaded(Threads::new(threads), Limits::default(), |d| {
            let mut frames = 0;
            d.push(&later, &mut |_| frames += 1).unwrap_err();
            frames
        });
        assert_eq!(frames, Ok(15), "{threads} threads");
    }
    let default = Limits::default();
    // Too little for the 80 by 64 samples, for the coefficients they can have, or for 20 macroblocks.
    for (max_allocation, max_elements) in [
        (4096, default.max_elements),
        (20_000, default.max_elements),
        (1 << 20, 19),
    ] {
        let small = Limits {
            max_allocation,
            max_elements,
            ..default
        };
        let refused = error(&data, small);
        assert!(matches!(refused, Error::TooLarge { .. }), "{refused:?}");
    }
}

#[test]
fn frames_come_out_before_the_stream_changes_size() {
    let mut data = file("half-b.m4v");
    data.extend(file("uneven.m4v"));
    let mut want = ffmpeg("half-b");
    want.extend(ffmpeg("uneven"));
    let one = decode(&mut Decoder::new(Limits::default()), &data, 100);
    assert_eq!(one, want);
    let four = decode_threaded(Threads::new(4), Limits::default(), |d| {
        decode(d, &data, 100)
    });
    assert_eq!(four.unwrap(), want);
}

#[test]
fn a_worker_that_stops_ends_the_decode_with_a_thread_error() {
    let data = file("half-b.m4v");
    let (sent, got) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let result = decode_threaded(Threads::new(2), Limits::default(), |d| {
            if let Some(w) = d.pictures.workers.as_mut() {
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
    assert_eq!(result, Ok(Err(Error::Thread)));
}
