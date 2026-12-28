//! Runs the jobs that write segments on the first part of a file, as a download that stopped
//! leaves it: they give what the whole file gives up to there, finish their list and say so. Jobs
//! that write one whole file refuse it, and a file that's damaged rather than cut stays an error.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::ffi::OsStr;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU32, Ordering};

use pieria_core::Limits;

/// Matroska, MP4 in fragments, and MP4 with its index in front, all with sound; the times of their
/// keyframes; and how many bytes come after the last frame.
const FILES: [(&str, &str, usize); 3] = [
    (
        "pieria-remux/tests/files/h264-aac.mkv",
        "0,1000000000,2000000000",
        64,
    ),
    (
        "pieria-mp4/tests/files/h264-aac-fragmented.mp4",
        "83333333,1083333333",
        110,
    ),
    ("pieria-mp4/tests/files/hevc-eac3.mp4", "0", 0),
];

/// A Matroska file with a text subtitle track.
const SUBTITLED: &str = "pieria-mkv/tests/files/h264-aac-srt.mkv";

/// A folder of its own, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static MADE: AtomicU32 = AtomicU32::new(0);
        let n = MADE.fetch_add(1, Ordering::Relaxed);
        let name = format!("pieria-cut-short-{}-{n}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn read(name: &str) -> Vec<u8> {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    std::fs::read(crates.join(name)).unwrap()
}

/// Where the clusters or samples of `file` start: after its tables.
fn body(file: &[u8]) -> usize {
    let find = |what: &[u8]| file.windows(what.len()).position(|w| w == what);
    let cluster = find(&[0x1F, 0x43, 0xB6, 0x75]);
    cluster.or_else(|| find(b"mdat")).unwrap()
}

/// A job's run on the bytes `file`: its output, and its segments in order with its list.
struct Ran {
    out: Output,
    segments: Vec<Vec<u8>>,
    list: String,
}

fn run(job: &str, file: &[u8], extra: &[&str]) -> Ran {
    let scratch = Scratch::new();
    let (path, dir) = (scratch.0.join("file"), scratch.0.join("out"));
    std::fs::write(&path, file).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_pieria"))
        .args([OsStr::new(job), path.as_os_str(), dir.as_os_str()])
        .args(extra)
        .output()
        .unwrap();
    let segments = (0..3).filter_map(|n| std::fs::read(dir.join(format!("seg{n}.ts"))).ok());
    Ran {
        out,
        segments: segments.collect(),
        list: std::fs::read_to_string(dir.join("segments.m3u8")).unwrap_or_default(),
    }
}

fn copy(file: &[u8], starts: &str, extra: &[&str]) -> Ran {
    let args = ["--video", "0", "--audio", "1", "--format", "ts", "--starts"];
    run("remux", file, &[&args[..], &[starts], extra].concat())
}

/// The frames of the segments' video, and the bytes of their sound, whose frames are gathered in
/// packets.
fn frames(segments: &[Vec<u8>]) -> (Vec<Vec<u8>>, Vec<u8>) {
    let all = segments.concat();
    let limits = Limits::default();
    let ts = pieria_ts::read(all.as_slice(), &limits).unwrap();
    let [video, sound] = [0, 1].map(|n| {
        let mut out = Vec::new();
        let Some(stream) = ts.programs[0].streams.get(n) else {
            return out;
        };
        pieria_ts::each_payload(all.as_slice(), &ts, stream.pid, &limits, |p| {
            out.push(p.data.clone());
            Ok(ControlFlow::Continue(()))
        })
        .unwrap();
        out
    });
    (video, sound.concat())
}

/// That `ran` ended well at a cut at `len` bytes: with that said, and its list finished.
fn assert_cut(ran: &Ran, len: usize, what: &str) {
    let said = String::from_utf8_lossy(&ran.out.stderr);
    assert!(ran.out.status.success(), "{what}: {said}");
    assert!(
        said.contains(&format!("cut short, at byte {len}")),
        "{what}: {said}"
    );
    assert!(ran.list.contains("#EXT-X-ENDLIST"), "{what}: {}", ran.list);
    let listed = ran.list.matches("#EXTINF").count();
    assert_eq!(listed, ran.segments.len(), "{what}: {}", ran.list);
}

#[test]
fn copies_hold_what_the_whole_files_do_up_to_the_cut() {
    for (name, starts, after) in FILES {
        let file = read(name);
        let whole = copy(&file, starts, &[]);
        assert!(whole.out.status.success() && whole.out.stderr.is_empty());
        let whole = frames(&whole.segments);
        let mut last = (0, 0);
        let from = body(&file) + 1500;
        let room = file.len() - after - 1 - from;
        for step in 0..=10 {
            let len = from + room * step / 10;
            let what = format!("{name} cut at {len}");
            let ran = copy(&file[..len], starts, &[]);
            assert_cut(&ran, len, &what);
            let got = frames(&ran.segments);
            assert!(whole.0.starts_with(&got.0), "{what}: the pictures");
            assert!(whole.1.starts_with(&got.1), "{what}: the sound");
            let held = (got.0.len(), got.1.len());
            assert!(held.0 >= last.0 && held.1 >= last.1, "{what}: {held:?}");
            last = held;
            let one = copy(&file[..len], starts, &["--threads", "1"]);
            assert!(one.segments == ran.segments, "{what}: on one thread");
        }
        // All but the frame that holds the last byte.
        assert!(last.0 + 1 >= whole.0.len(), "{name}: {last:?}");
    }
}

#[test]
fn a_later_run_ends_where_the_full_one_does() {
    for (name, starts, after) in FILES.into_iter().filter(|f| f.1.contains(',')) {
        let file = read(name);
        let len = file.len() - after - 600;
        let full = frames(&copy(&file[..len], starts, &[]).segments);
        let later = copy(&file[..len], starts, &["--from", "1"]);
        assert_cut(&later, len, name);
        let later = frames(&later.segments);
        assert!(!later.0.is_empty(), "{name}");
        assert!(full.0.ends_with(&later.0), "{name}: the pictures");
        assert!(full.1.ends_with(&later.1), "{name}: the sound");
        // One of a segment the file ends before says so rather than write an empty list.
        let short = copy(&file[..body(&file) + 2500], starts, &["--from", "1"]);
        assert_eq!(short.out.status.code(), Some(5), "{name}");
    }
}

#[test]
fn sound_alone_and_made_anew_end_there_too() {
    for (name, starts, after) in FILES {
        let file = read(name);
        let len = file.len() - after - 1;
        let cut = &file[..len];
        let alone = ["--audio", "1", "--format", "ts", "--starts", starts];
        let alone = run("remux", cut, &alone);
        let said = String::from_utf8_lossy(&alone.out.stderr);
        assert!(alone.out.status.success(), "{name}: {said}");
        assert!(alone.list.contains("#EXT-X-ENDLIST"), "{name}");
        let anew = copy(cut, starts, &["--audio-codec", "aac"]);
        assert_cut(&anew, len, name);
        assert!(!frames(&anew.segments).1.is_empty(), "{name}");
    }
}

/// `file` transcoded on the processor with `extra` options.
fn transcode(file: &[u8], extra: &[&str]) -> Ran {
    let args = "--video 0 --audio 1 --codec h264 --qp 40 --api cpu --encoder cpu";
    let args: Vec<&str> = args.split(' ').chain(extra.iter().copied()).collect();
    run("transcode", file, &args)
}

#[test]
fn transcodes_every_whole_picture() {
    for (name, starts, after) in FILES {
        let file = read(name);
        let len = file.len() - after - 600;
        let copied = frames(&copy(&file[..len], starts, &[]).segments);
        let ran = transcode(&file[..len], &["--starts", starts]);
        assert_cut(&ran, len, name);
        let said = String::from_utf8_lossy(&ran.out.stdout);
        assert!(said.contains(&format!("\"cut_short_at\":{len}")), "{said}");
        let pictures = frames(&ran.segments).0.len();
        // The copy ends at the first frame of either track that the file doesn't hold.
        assert!(pictures >= copied.0.len(), "{name}: {pictures}");
        let whole = transcode(&file, &["--starts", starts]);
        let said = String::from_utf8_lossy(&whole.out.stdout);
        assert!(whole.out.status.success() && !said.contains("cut_short_at"));
    }
}

#[test]
fn lists_the_keyframes_the_file_holds() {
    for (name, ..) in FILES {
        let file = read(name);
        let scratch = Scratch::new();
        let path = scratch.0.join("file");
        std::fs::write(&path, &file[..body(&file) + 2500]).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_pieria"))
            .args([OsStr::new("keyframes"), path.as_os_str()])
            .output()
            .unwrap();
        assert!(out.status.success(), "{name}");
        let listed = String::from_utf8_lossy(&out.stdout);
        let listed = listed.matches("\"pts_ns\"").count();
        assert_eq!(listed, 1, "{name}");
    }
}

#[test]
fn one_whole_file_isnt_made_of_a_part() {
    for (name, _, after) in FILES {
        let file = read(name);
        let cut = &file[..file.len() - after - 600];
        let ran = transcode(cut, &["--format", "mp4"]);
        assert_eq!(ran.out.status.code(), Some(5), "{name}");
    }
}

/// Where the top-level atoms of `file` start, with their kinds.
fn atoms(file: &[u8]) -> Vec<(usize, [u8; 4])> {
    let (mut at, mut found) = (0, Vec::new());
    while let Some(head) = file.get(at..at + 8) {
        found.push((at, head[4..].try_into().unwrap()));
        at += u32::from_be_bytes(head[..4].try_into().unwrap()) as usize;
    }
    found
}

/// Every sample of a track read, the file still says that there was to be more: a Matroska file
/// between two clusters, and one in fragments with a fragment and none of its data, or with data
/// that no sample read lies in.
#[test]
fn a_cut_shows_where_every_frame_there_was_read() {
    let file = read(FILES[0].0);
    let mkv = pieria_mkv::read(file.as_slice(), &Limits::default()).unwrap();
    let cues = pieria_mkv::read_cues(file.as_slice(), &mkv, &Limits::default()).unwrap();
    let cluster = usize::try_from(cues[2].cluster_at).unwrap();
    let fragments = read(FILES[1].0);
    let moofs: Vec<usize> = atoms(&fragments)
        .into_iter()
        .filter_map(|(at, kind)| (&kind == b"moof").then_some(at))
        .collect();
    let last = *moofs.last().unwrap();
    let data = atoms(&fragments)
        .into_iter()
        .find(|a| a.0 > last)
        .unwrap()
        .0;
    let cuts = [
        (&file[..cluster], FILES[0].1),
        (&file[..cluster + 5], FILES[0].1),
        (&fragments[..data], FILES[1].1),
        (&fragments[..last + 20], FILES[1].1),
    ];
    for (n, (cut, starts)) in cuts.into_iter().enumerate() {
        assert_cut(&copy(cut, starts, &[]), cut.len(), "copied");
        let ran = transcode(cut, &["--starts", starts]);
        assert!(ran.out.status.success(), "{n}: {:?}", ran.out);
        let one = transcode(cut, &["--format", "mp4"]);
        assert_eq!(one.out.status.code(), Some(5), "{n}: one file");
        for to in ["alac", "aac", "flac"] {
            let ran = run("convert", cut, &["--to", to]);
            assert_eq!(ran.out.status.code(), Some(5), "{n}: {to}");
        }
        let ran = run("remux", cut, &["--format", "mkv"]);
        assert_eq!(ran.out.status.code(), Some(5), "{n}: mkv");
    }
}

#[test]
fn bytes_left_behind_a_whole_file_arent_a_cut() {
    let (name, starts, _) = FILES[2];
    let mut file = read(name);
    file.push(b'\n');
    let ran = copy(&file, starts, &[]);
    assert!(ran.out.status.success() && ran.out.stderr.is_empty());
    assert!(
        run("remux", &file, &["--format", "mkv"])
            .out
            .status
            .success()
    );
}

#[test]
fn subtitles_from_the_cut_file_are_burned_in() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let path = crates.join(SUBTITLED);
    let file = std::fs::read(&path).unwrap();
    let cut = &file[..file.len() * 2 / 3];
    let scratch = Scratch::new();
    let subtitles = scratch.0.join("subtitles.mkv");
    std::fs::write(&subtitles, cut).unwrap();
    let burn = ["--subtitles", subtitles.to_str().unwrap()];
    let ran = transcode(cut, &[&burn[..], &["--starts", "0"]].concat());
    assert_cut(&ran, cut.len(), "burned in");
    // The pictures are all there, the subtitles not: one file isn't made of them.
    let ran = transcode(&file, &[&burn[..], &["--format", "mp4"]].concat());
    assert_eq!(ran.out.status.code(), Some(5));
}

/// A later run looks for the sound that goes with its keyframe, and the file ends before any.
#[test]
fn a_later_run_starts_with_the_last_picture_the_file_holds() {
    let (name, starts, _) = FILES[1];
    let file = read(name);
    let movie = pieria_mp4::read(file.as_slice(), &Limits::default()).unwrap();
    let video = movie.tracks[0].id;
    let limits = Limits::default();
    let key = pieria_mp4::fragments(file.as_slice(), &movie, &limits)
        .map(Result::unwrap)
        .find(|f| f.track == video && f.sample.sync)
        .unwrap()
        .sample;
    let end = usize::try_from(key.offset).unwrap() + key.size as usize;
    let full = copy(&file[..end], starts, &[]);
    assert_cut(&full, end, "full");
    let later = copy(&file[..end], starts, &["--from", "1"]);
    assert_cut(&later, end, "later");
}

#[test]
fn a_whole_file_with_a_size_that_runs_past_its_end_is_damaged() {
    let (name, starts, _) = FILES[0];
    let mut file = read(name);
    let mkv = pieria_mkv::read(file.as_slice(), &Limits::default()).unwrap();
    // The second cluster's size.
    let cues = pieria_mkv::read_cues(file.as_slice(), &mkv, &Limits::default()).unwrap();
    let at = usize::try_from(cues[1].cluster_at).unwrap();
    assert_eq!(file[at..at + 4], [0x1F, 0x43, 0xB6, 0x75]);
    let width = file[at + 4].leading_zeros() as usize + 1;
    file[at + 4 + width - 2] |= 0x0F;
    let ran = copy(&file, starts, &[]);
    assert_eq!(ran.out.status.code(), Some(5));
    assert!(!ran.list.contains("#EXT-X-ENDLIST"));
}
