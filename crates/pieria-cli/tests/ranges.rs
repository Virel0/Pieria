//! Drive a real command one byte range at a time, with no path in its arguments.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

#[path = "ranges/check.rs"]
mod check;

#[path = "ranges/fallback.rs"]
mod fallback;

#[path = "ranges/m2ts.rs"]
mod m2ts;

#[path = "ranges/timed_text.rs"]
mod timed_text;

#[path = "ranges/surround.rs"]
mod surround;

#[path = "ranges/transcode.rs"]
mod transcode;

use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};

fn command() -> Command {
    let mut child = Command::new(env!("CARGO_BIN_EXE_pieria"));
    child
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    child
}

fn take<const N: usize>(pipe: &mut impl Read) -> [u8; N] {
    let mut bytes = [0; N];
    pipe.read_exact(&mut bytes).unwrap();
    bytes
}

fn serve(args: &[&str], file: &[u8]) -> Vec<u8> {
    exchange(args, file).unwrap()
}

// When a read or cut fails, command output must end after the last range
// request, before the J marker or any segment data.
fn exchange(args: &[&str], file: &[u8]) -> Result<Vec<u8>, i32> {
    counted_exchange(args, file).map(|(answer, _)| answer)
}

fn counted_exchange(args: &[&str], file: &[u8]) -> Result<(Vec<u8>, usize), i32> {
    answer(command().args(args), file)
}

fn answer(job: &mut Command, file: &[u8]) -> Result<(Vec<u8>, usize), i32> {
    let mut child = job.spawn().unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = child.stdout.take().unwrap();
    input.write_all(&(file.len() as u64).to_be_bytes()).unwrap();
    let mut requests = 0;
    loop {
        let mut kind = [0];
        if output.read(&mut kind).unwrap() == 0 {
            let result = child.wait_with_output().unwrap();
            assert!(!result.status.success());
            assert!(result.stdout.is_empty());
            assert!(!String::from_utf8_lossy(&result.stderr).contains("Private"));
            return Err(result.status.code().unwrap());
        }
        if kind == *b"J" {
            break;
        }
        assert_eq!(kind, *b"R");
        let start = u64::from_be_bytes(take(&mut output));
        let length = u32::from_be_bytes(take(&mut output));
        assert!((1..=262144).contains(&length));
        let end = start.checked_add(length.into()).unwrap();
        assert!(end <= file.len() as u64);
        input
            .write_all(&file[start as usize..end as usize])
            .unwrap();
        requests += 1;
        assert!(requests < 10000);
    }
    assert!(requests > 0);
    let mut answer = Vec::new();
    output.read_to_end(&mut answer).unwrap();
    let result = child.wait_with_output().unwrap();
    assert!(result.status.success());
    assert!(result.stderr.is_empty());
    Ok((answer, requests))
}

#[test]
fn commands_match_the_local_commands_byte_for_byte() {
    for (container, name) in [("mp4", "h264-aac-text.mp4"), ("mkv", "h264-aac-srt.mkv")] {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("../pieria-{container}/tests/files/{name}"));
        let file = std::fs::read(&path).unwrap();
        for (job, args) in [
            (
                "subtitles",
                &["subtitles-source", "2", "--to", "webvtt"][..],
            ),
            ("probe", &["probe-source"][..]),
            ("keyframes", &["keyframes-source"][..]),
            ("keyframes", &["keyframes-source", "0"][..]),
        ] {
            let direct = command()
                .arg(job)
                .arg(&path)
                .args(&args[1..])
                .output()
                .unwrap();
            assert!(direct.status.success());
            assert_eq!(serve(args, &file), direct.stdout);
        }
    }
}

#[test]
fn incomplete_or_invalid_input_never_produces_a_report() {
    for (input, issued_read) in [
        (b"secret".to_vec(), false),
        (1024u64.to_be_bytes().to_vec(), true),
    ] {
        let mut child = command().arg("probe-source").spawn().unwrap();
        child.stdin.take().unwrap().write_all(&input).unwrap();
        let result = child.wait_with_output().unwrap();
        assert_eq!(result.status.code(), Some(3));
        assert_eq!(result.stdout.len(), if issued_read { 13 } else { 0 });
        assert_eq!(result.stderr, b"pieria: can't read the source\n");
    }
    for args in [
        &["subtitles-source", "-1", "--to", "webvtt"][..],
        &["subtitles-source", "2", "--to", "ass"][..],
        &["subtitles-source", "2"][..],
        &["subtitles-source", "2", "--to", "webvtt", "--other"][..],
        &["segment-source", "0", "0", "first", "end"][..],
        &["segment-source", "0", "none", "2", "1"][..],
        &["probe-source", "extra"][..],
        &["keyframes-source", "-1"][..],
        &["keyframes-source", "1", "2"][..],
        &["init-source", "0", "0"][..],
        &["init-source", "0", "none", "first"][..],
        &["fragment-source", "0", "none", "first", "end"][..],
        &["fragment-source", "0", "none", "first", "end", "0"][..],
        &["fragment-source", "0", "none", "44", "3", "2"][..],
    ] {
        let result = command().args(args).output().unwrap();
        assert_eq!(result.status.code(), Some(2));
        assert!(result.stdout.is_empty());
    }
}

#[test]
fn host_segments_contain_aligned_transport_packets() {
    for (container, name) in [("mp4", "h264-aac-text.mp4"), ("mkv", "h264-aac-srt.mkv")] {
        let file = std::fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join(format!("../pieria-{container}/tests/files/{name}")),
        )
        .unwrap();
        for audio in ["none", "1"] {
            let data = serve(&["segment-source", "0", audio, "first", "end"], &file);
            assert!(!data.is_empty());
            assert_eq!(data.len() % 188, 0);
            assert!(data.as_chunks::<188>().0.iter().all(|p| p[0] == 0x47));
        }
    }
}

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../pieria-remux/tests/files")
            .join(name),
    )
    .unwrap()
}

// Use the same FFmpeg reference segments as remux_ts, dropping the DVB service table.
fn reference(name: &str) -> Vec<u8> {
    let data = fixture(name);
    let (packets, tail) = data.as_chunks::<188>();
    assert!(tail.is_empty());
    packets
        .iter()
        .filter(|packet| u16::from_be_bytes([packet[1] & 31, packet[2]]) != 0x11)
        .flatten()
        .copied()
        .collect()
}

#[test]
fn only_the_requested_keyframe_interval_is_returned() {
    let data = serve(
        &["segment-source", "0", "1", "first", "2000000000"],
        &fixture("h264-bframes.mp4"),
    );
    assert!(data == reference("h264-bframes-mp4.0.ts"));

    let mut data = serve(
        &["segment-source", "0", "1", "1000000000", "2000000000"],
        &fixture("h264-aac.mkv"),
    );
    // Check and undo just the counter reset flags before comparing the whole
    // segment, including the AAC packets around both cuts.
    let mut seen = std::collections::BTreeSet::new();
    let (packets, tail) = data.as_chunks_mut::<188>();
    assert!(tail.is_empty());
    for p in packets {
        let pid = u16::from_be_bytes([p[1] & 31, p[2]]);
        if !seen.insert(pid) {
            continue;
        }
        assert_ne!(p[3] & 0x20, 0);
        assert_ne!(p[5] & 0x80, 0);
        if matches!(pid, 0 | 4096) {
            assert_eq!(p[4], 1);
            p[3] &= !0x20;
            p.copy_within(6..188, 4);
            p[186..].fill(0xff);
        } else {
            p[5] &= !0x80;
        }
    }
    assert_eq!(seen.len(), 4);
    assert!(data == reference("h264-aac-mkv-from1.0.ts"));
}

#[test]
fn bad_cuts_and_failed_reads_never_publish_partial_media() {
    let file = fixture("h264-aac.mkv");
    for (start, end) in [("first", "1111000000"), ("1111000000", "end"), ("0", "10")] {
        assert_eq!(
            exchange(&["segment-source", "0", "1", start, end], &file),
            Err(5)
        );
    }
    let mut child = command()
        .args(["segment-source", "0", "none", "first", "end"])
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(&(file.len() as u64).to_be_bytes())
        .unwrap();
    let result = child.wait_with_output().unwrap();
    assert_eq!(result.status.code(), Some(3));
    assert_eq!(result.stdout.len(), 13);
    assert_eq!(result.stdout[0], b'R');
    assert_eq!(result.stderr, b"pieria: can't read the source\n");
}

fn body<'a>(bytes: &'a [u8], kind: &[u8; 4]) -> &'a [u8] {
    let offset = bytes.windows(4).position(|b| b == kind).unwrap();
    let len = u32::from_be_bytes(bytes[offset - 4..offset].try_into().unwrap()) as usize;
    &bytes[offset + 4..offset + len - 4]
}

#[test]
fn hevc_init_keeps_transfer_mastering_and_light_levels() {
    let mkv = include_bytes!("../../pieria-mkv/tests/files/hevc-mastering.mkv");
    let init = serve(&["init-source", "0", "none"], mkv);
    assert_eq!(body(&init, b"colr"), b"nclx\0\x09\0\x10\0\x09\0");
    assert_eq!(body(&init, b"clli"), &[3, 232, 1, 144]);
    let m = body(&init, b"mdcv");
    assert_eq!(m.len(), 24);
    assert_eq!(&m[..2], &13250u16.to_be_bytes());
    assert_eq!(&m[8..10], &34000u16.to_be_bytes());
    assert_eq!(&m[16..20], &10000000u32.to_be_bytes());
    assert_eq!(&m[20..], &1u32.to_be_bytes());

    let mp4 = fixture("hevc-hdr.mp4");
    let init = serve(&["init-source", "0", "none"], &mp4);
    for kind in [b"colr", b"clli", b"mdcv"] {
        assert_eq!(body(&init, kind), body(&mp4, kind));
    }
    let media = serve(&["fragment-source", "0", "none", "first", "end", "1"], &mp4);
    let combined = [init, media].concat();
    let probe = serve(&["probe-source"], &combined);
    assert!(String::from_utf8(probe).unwrap().contains(r#""hdr":"pq""#));
}

#[test]
fn hevc_fragments_have_stable_timing_and_sequence_regardless_of_request_order() {
    for file in [fixture("hevc-aac.mp4"), fixture("hevc-aac.mkv")] {
        let init = serve(&["init-source", "0", "1"], &file);
        assert_eq!(&init[4..8], b"ftyp");
        assert!(!body(&init, b"hvcC").is_empty());
        let second = ["fragment-source", "0", "1", "1000000000", "end", "2"];
        let later = serve(&second, &file);
        let first = serve(
            &["fragment-source", "0", "1", "first", "1000000000", "1"],
            &file,
        );
        assert_eq!(later, serve(&second, &file));
        let mut previous = 0;
        for (n, data) in [(1u32, first), (2u32, later)] {
            assert_eq!(&data[4..8], b"styp");
            assert_eq!(&body(&data, b"mfhd")[4..], &n.to_be_bytes());
            assert_eq!(data.windows(4).filter(|b| *b == b"moof").count(), 1);
            let tfdt = u64::from_be_bytes(body(&data, b"tfdt")[4..].try_into().unwrap());
            assert!(tfdt > previous);
            previous = tfdt;
            assert_eq!(data.windows(4).filter(|b| *b == b"traf").count(), 2);
            assert!(!body(&data, b"mdat").is_empty());
        }
        assert!(
            exchange(
                &["fragment-source", "0", "1", "first", "500000000", "1"],
                &file
            )
            .is_err()
        );
    }
}

// The same frames, moved so that a seek finds the audio due with its keyframe stored before it.
#[test]
fn every_fragment_keeps_the_audio_stored_ahead_of_its_keyframe() {
    for (plain, moved) in [
        ("hevc-aac.mp4", "hevc-audio-first.mp4"),
        ("hevc-aac.mkv", "hevc-show-order.mkv"),
    ] {
        let (plain, moved) = (fixture(plain), fixture(moved));
        for cut in [
            ["first", "1000000000", "1"],
            ["1000000000", "2000000000", "2"],
            ["2000000000", "end", "3"],
        ] {
            let args = [&["fragment-source", "0", "1"][..], &cut].concat();
            let (plain, moved) = (serve(&args, &plain), serve(&args, &moved));
            assert!(body(&plain, b"mdat") == body(&moved, b"mdat"), "{cut:?}");
        }
    }
}

#[test]
fn host_fragments_refuse_dolby_vision_without_publishing_any_bytes() {
    for name in ["dolby-vision-7-fel.mkv", "dolby-vision-81.mp4"] {
        let file = fixture(name);
        for args in [
            &["init-source", "0", "none"][..],
            &["fragment-source", "0", "none", "first", "end", "1"][..],
        ] {
            assert_eq!(exchange(args, &file), Err(4));
        }
    }
}

#[test]
fn opt_in_dolby_vision_preserves_the_record_and_each_picture_with_its_rpu() {
    let file = fixture("dolby-vision-81.mp4");
    let init = serve(&["init-source", "0", "none", "--dolby-vision"], &file);
    assert!(init.windows(4).any(|b| b == b"dvh1"));
    assert_eq!(body(&init, b"dvvC"), body(&file, b"dvvC"));
    let frag = serve(
        &[
            "fragment-source",
            "0",
            "none",
            "first",
            "end",
            "1",
            "--dolby-vision",
        ],
        &file,
    );
    assert_eq!(body(&frag, b"mdat"), body(&file, b"mdat"));
    let report = serve(&["probe-source"], &[init, frag].concat());
    assert!(
        String::from_utf8(report)
            .unwrap()
            .contains(r#""dolby_vision":{"profile":8,"level":1,"compatibility":1}"#)
    );
}

#[test]
fn no_partial_result_on_missing_layer_metadata_or_damaged_rpu() {
    let args = &["init-source", "0", "none", "--dolby-vision"];
    for name in [
        "hevc-hdr.mp4",
        "dolby-vision-7-fel.mkv",
        "dolby-vision-7-mel.mp4",
    ] {
        assert!(exchange(args, &fixture(name)).is_err());
    }
    let file = fixture("dolby-vision-81.mp4");
    let record = file.windows(4).position(|s| s == b"dvvC").unwrap() + 4;
    let rpu = file.windows(3).position(|s| s == [124, 1, 25]).unwrap();
    for (at, flip) in [
        (record + 3, 2),
        (record + 3, 4),
        (record + 4, 4),
        (rpu, 2),
        (rpu, 252),
        (rpu + 6, 1),
    ] {
        let mut broken = file.clone();
        broken[at] ^= flip;
        assert!(exchange(args, &broken).is_err());
    }
    let mut late = file.clone();
    let last = file.windows(3).rposition(|s| s == [124, 1, 25]).unwrap();
    assert!(last > rpu);
    late[last + 7] ^= 1;
    assert!(exchange(args, &late).is_ok());
    assert!(
        exchange(
            &[
                "fragment-source",
                "0",
                "none",
                "first",
                "end",
                "1",
                "--dolby-vision"
            ],
            &late
        )
        .is_err()
    );
}

#[test]
fn book_source_refuses_ambiguous_or_partial_tags_without_reporting_values() {
    // Preserve the real stream header and audio payload around a small comment area.
    let original = include_bytes!("../../pieria-flac/tests/files/level-8.flac");
    let mut end = 4usize;
    loop {
        let header = &original[end..end + 4];
        end += 4 + u32::from_be_bytes([0, header[1], header[2], header[3]]) as usize;
        if header[0] & 128 != 0 {
            break;
        }
    }
    let make = |extra: Option<&[u8]>, count: u32| {
        let mut data = Vec::from(0u32.to_le_bytes());
        data.extend(count.to_le_bytes());
        for field in [b"TITLE=PrivateBook".as_slice(), b"artist=PrivateReader"]
            .into_iter()
            .chain(extra)
        {
            data.extend((field.len() as u32).to_le_bytes());
            data.extend(field);
        }
        let mut file = original[..42].to_vec();
        file[4] = 0;
        file.extend([132, 0, 0, data.len() as u8]);
        file.extend(data);
        file.extend(&original[end..]);
        file
    };
    let valid = make(None, 2);
    assert_eq!(
        serve(&["book-source"], &valid),
        serve(&["probe-source"], &valid)
    );
    for bad in [
        make(None, 3),
        make(Some(b"title=more"), 3),
        make(Some(b"CHAPTER001=0"), 3),
        make(Some(b"artist=\xff"), 3),
    ] {
        assert!(exchange(&["book-source"], &bad).is_err());
    }
}

#[test]
fn book_source_accepts_a_long_books_movie_atom() {
    let atom = |kind: &[u8], body: &[u8]| {
        let size = u32::try_from(body.len() + 8).unwrap();
        [&size.to_be_bytes(), kind, body].concat()
    };
    let original = include_bytes!("../../pieria-alac/tests/files/ff-mono16.m4a");
    let last = |tag: &[u8]| original.windows(4).rposition(|w| w == tag).unwrap() - 4;
    // The movie ends the file, and its user data ends the movie.
    let (moov, udta) = (last(b"moov"), last(b"udta"));
    let make = |tags: &[u8]| {
        let title = atom(
            b"\xa9nam",
            &atom(b"data", &[&[0, 0, 0, 1, 0, 0, 0, 0], tags].concat()),
        );
        let handler = atom(b"hdlr", &[&[0; 8], b"mdir".as_slice(), &[0; 13]].concat());
        let meta = [&[0; 4], handler.as_slice(), &atom(b"ilst", &title)].concat();
        let movie = [
            &original[moov + 8..udta],
            // More bytes than the sample sizes of an hour and a half take.
            &atom(b"free", &vec![0; 1 << 20]),
            &atom(b"udta", &atom(b"meta", &meta)),
        ]
        .concat();
        [&original[..moov], &atom(b"moov", &movie)].concat()
    };
    let long = make(b"PrivateBook");
    let report = serve(&["book-source"], &long);
    assert!(String::from_utf8_lossy(&report).contains("PrivateBook"));
    assert_eq!(report, serve(&["probe-source"], &long));
    assert_eq!(
        exchange(&["book-source"], &make(b"PrivateBook\0more")),
        Err(4)
    );
}
