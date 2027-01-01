//! What isn't there, or wasn't heard, must never read as good: the files of these tests are the
//! others' with parts zeroed, cut off, moved in time or claiming far more than they hold.

use std::ops::{ControlFlow, Range};

use super::*;

macro_rules! file {
    ($name:literal) => {
        include_bytes!(concat!("../../tests/files/", $name)).as_slice()
    };
}

pub(super) const CLUSTER: [u8; 4] = [0x1F, 0x43, 0xB6, 0x75];
pub(super) const CUES: [u8; 4] = [0x1C, 0x53, 0xBB, 0x6B];

/// Where `id` stands in `file`.
pub(super) fn all(file: &[u8], id: [u8; 4]) -> Vec<usize> {
    let found = file.windows(4).enumerate().filter(|(_, w)| *w == id);
    found.map(|(i, _)| i).collect()
}

/// `file` with these bytes zeroed.
pub(super) fn zeroed(file: &[u8], part: Range<usize>) -> Vec<u8> {
    let mut file = file.to_vec();
    file[part].fill(0);
    file
}

/// Whether anything good is said of a track's sound.
fn good(r: &Report) -> bool {
    r.audio.iter().any(|a| a.damaged == Some(false))
}

#[test]
fn clusters_that_are_gone_arent_taken_for_others() {
    let file = file!("dubs.mkv");
    let clusters = all(file, CLUSTER);
    let cues = *all(file, CUES).last().unwrap();
    // All but the first seconds: the cues still name the rest.
    assert!(!good(&checked(&zeroed(file, clusters[6]..cues))));
    assert!(!good(&checked(&zeroed(file, clusters[12]..cues))));
    // Cues that point a little beside each cluster.
    let mut lie = file.to_vec();
    for at in cues..lie.len() - 2 {
        // CueClusterPosition, of 3 bytes.
        if lie[at] == 0xF1 && lie[at + 1] == 0x83 {
            lie[at + 4] ^= 1;
        }
    }
    assert_ne!(lie, file);
    let r = checked(&lie);
    assert!(!good(&r));
    assert_eq!(why(&r, Finds::Damaged, &[1]), Some(Reason::Missing));
}

#[test]
fn a_clip_without_cues_is_still_known_by_its_clusters() {
    // Its last place lies in a cluster that no other follows.
    let r = checked(&without_cues(file!("silent.mkv")));
    assert_eq!(r.audio[1].damaged, Some(false));
    let file = without_cues(file!("dubs.mkv"));
    let clusters = all(&file, CLUSTER);
    let r = checked(&zeroed(&file, clusters[10]..clusters[clusters.len() - 1]));
    assert!(!good(&r));
}

/// A block: the sample it starts at, how many it has, and the sum of them.
type Block = (i64, usize, f64);

/// The cluster of a Matroska file that holds this time.
fn cluster(file: &[u8], ms: u64) -> Option<u64> {
    let limits = Limits::default();
    let mkv = pieria_mkv::read(file, &limits).ok()?;
    let mut clusters = all(file, CLUSTER)
        .into_iter()
        .filter_map(|at| pieria_mkv::cluster_after(file, &mkv, at as u64, 1, &limits).unwrap());
    clusters.rfind(|c| c.time <= ms).map(|c| c.at)
}

/// What `file` has of its first audio track from these milliseconds on, or from a cluster.
fn blocks(file: &[u8], from_ms: u64, cluster: Option<u64>) -> Vec<Block> {
    let until = (from_ms as i64 + 4100) * 48;
    let mut all = Vec::new();
    let mut each = |audio: &pieria_audio::Audio<'_>, _: &[u32], at: i64| {
        let pieria_audio::Audio::Float(b) = audio else {
            panic!("a lossy codec's");
        };
        let sum = b.samples.iter().map(|&s| f64::from(s.abs())).sum();
        all.push((at, b.len, sum));
        Ok(if at > until {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        })
    };
    let limits = Limits::default();
    let ns = from_ms * 1_000_000;
    // One that breaks off gives what came before.
    let _ = if let Some(at) = cluster {
        pieria_audio::each_block_at_cluster(file, 1, &limits, at, &mut each)
    } else if file[0] == 0x47 {
        pieria_audio::each_block_placed(file, 1, &limits, ns, &mut each)
    } else {
        pieria_audio::each_block_from(file, Some(1), &limits, ns, |_| {}, &mut each)
    };
    all
}

#[test]
fn a_hole_anywhere_in_what_is_heard_is_never_called_whole() {
    let mut state = 5_u32;
    let mut next = |below: usize| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 8) as usize % below
    };
    let (mut hit, mut told) = (0, 0);
    for file in [file!("dubs.mkv"), file!("dubs.mp4"), file!("dubs.ts")] {
        let clean = checked(file);
        // AAC, which notices; the other tracks are Opus.
        let start = clean.file.as_ref().unwrap().start_ns.unwrap_or(0) / 1_000_000;
        let heard: Vec<Range<i64>> = clean.audio[0]
            .passages
            .iter()
            .map(|p| {
                let from = p.at_ms as i64 + start;
                from * 48..(from + p.length_ms as i64) * 48
            })
            .collect();
        let from_ms = |p: &Range<i64>| (p.start / 48).unsigned_abs();
        let at: Vec<Option<u64>> = heard.iter().map(|p| cluster(file, from_ms(p))).collect();
        let every = |file: &[u8]| -> Vec<Block> {
            let places = heard.iter().zip(&at);
            let each = places.flat_map(|(p, &at)| {
                let all = blocks(file, from_ms(p), at).into_iter();
                all.filter(|b| p.contains(&b.0)).collect::<Vec<_>>()
            });
            each.collect()
        };
        let whole = every(file);
        for _ in 0..8 {
            let length = [1000, 4000, 16_000, 60_000][next(4)];
            let from = next(file.len() - length);
            let holed = zeroed(file, from..from + length);
            let Ok(r) = check(&holed, &Options::default(), &Limits::default()) else {
                continue;
            };
            holds_together(&r);
            for (a, b) in r.alike.iter().zip(&clean.alike) {
                assert!(a.same.is_none_or(|s| Some(s) == b.same), "{a:?}");
            }
            let left = every(&holed);
            // A hole moves what follows by a sample, as times are rounded.
            let same = |a: &Block, b: &Block| {
                a.0.abs_diff(b.0) < 100 && (a.2 - b.2).abs() <= 0.01 + b.2 / 100.0
            };
            let gone = |b: &&Block| {
                let inside =
                    |p: &Range<i64>| b.0 >= p.start + 1024 && b.0 + b.1 as i64 + 1024 <= p.end;
                heard.iter().any(inside) && !left.iter().any(|a| same(a, b))
            };
            // One block beside a hole may only sound otherwise, as frames overlap.
            if whole.iter().filter(gone).count() < 2 {
                continue;
            }
            hit += 1;
            let damaged = r
                .audio
                .iter()
                .find(|a| a.stream == 1)
                .and_then(|a| a.damaged);
            assert_ne!(damaged, Some(false), "{from} {length}");
            told += usize::from(damaged == Some(true));
        }
    }
    assert!(hit > 6 && told * 3 > hit * 2, "{told} of {hit}");
}

#[test]
fn sound_past_a_hole_is_where_its_time_puts_it() {
    let file = file!("dubs.ts");
    // A whole second and more, well inside the film.
    let packets = file.len() / 188;
    let hole = packets * 45 / 100 * 188..packets * 60 / 100 * 188;
    let r = checked(&zeroed(file, hole));
    let clean = checked(file);
    let last = |r: &Report| r.audio[0].passages.last().unwrap().at_ms;
    assert!(last(&r).abs_diff(last(&clean)) < 50);
    assert_eq!(pair(&r, 1, 2).same, Some(false));
}

#[test]
fn a_hole_in_one_of_two_same_tracks_doesnt_make_them_differ() {
    let file = file!("dubs.mkv");
    let mut holed = file.to_vec();
    let limits = Limits::default();
    let mkv = pieria_mkv::read(file, &limits).unwrap();
    // The first audio track's frames from 9 to 11 s, emptied out where they lie.
    let track = mkv.tracks[1].number;
    let mut emptied = 0;
    pieria_mkv::each_frame(file, &mkv, &[track], None, &limits, |f| {
        if (9000..11_000).contains(&f.timestamp) {
            let at = file
                .windows(f.data.len())
                .position(|w| w == f.data)
                .unwrap();
            holed[at..at + f.data.len()].fill(0);
            emptied += 1;
        }
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    assert!(emptied > 80);
    let r = checked(&holed);
    assert_eq!(r.audio[0].damaged, Some(true));
    let holes = r.audio[0]
        .passages
        .iter()
        .filter(|p| p.heard_ms < p.length_ms);
    assert!(holes.count() > 0 || r.audio[0].passages.iter().any(|p| p.length_ms < 4000));
    let twice = pair(&r, 1, 2);
    assert_ne!(twice.same, Some(false), "{twice:?}");
    assert_eq!(twice.unlike, 0.0, "{twice:?}");
}

/// `file`, a Matroska one, with the frames of its first audio track from these times in ms on
/// given to a track that isn't there.
fn without_frames(file: &[u8], times: Range<i64>) -> Vec<u8> {
    let mut out = file.to_vec();
    let limits = Limits::default();
    let mkv = pieria_mkv::read(file, &limits).unwrap();
    let track = mkv.tracks[1].number;
    let number = 0x80 | track as u8;
    let mut from = 0;
    pieria_mkv::each_frame(file, &mkv, &[track], None, &limits, |f| {
        // The track's number, a time of two bytes and the flags come before the frame.
        let own = |at: &usize| file[at - 4] == number && file[*at..].starts_with(&f.data);
        from = (from + 4..file.len()).find(own).unwrap();
        if times.contains(&f.timestamp) {
            out[from - 4] = 0xFE;
        }
        from += f.data.len();
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    out
}

#[test]
fn a_hole_at_a_passages_edge_is_found_or_left_open() {
    let file = file!("dubs.mkv");
    // The second passage is from 7.4 to 11.4 s, from a cluster that starts at 7.
    let place = |r: &Report| {
        let all = r.audio[0].passages.iter();
        let own = all.filter(|p| (7000..11_500).contains(&p.at_ms));
        own.map(|p| (p.at_ms, p.length_ms, p.heard_ms))
            .next()
            .unwrap()
    };
    assert_eq!(place(&checked(file)), (7397, 4032, 4032));
    for (times, damaged) in [
        // Sound on both sides of an edge.
        (7100..8200, Some(true)),
        (10_500..13_000, Some(true)),
        // None before or after it that was read.
        (7000..9000, None),
        (10_500..40_000, None),
        // Inside.
        (9000..9500, Some(true)),
    ] {
        let r = checked(&without_frames(file, times.clone()));
        assert_eq!(r.audio[0].damaged, damaged, "{times:?}");
        let (at, length, heard) = place(&r);
        let end = at + length;
        let hole = (times.start.max(7397) as u64, times.end.min(11_429) as u64);
        let most = 4032 - (hole.1 - hole.0) + 50;
        assert!(heard <= most, "{times:?}: {heard} of {most}");
        if times.start < 7397 {
            assert!(at + 25 > hole.1, "{times:?}: {at}");
        }
        if times.end > 11_429 {
            assert!(end < hole.0 + 50, "{times:?}: {end}");
        }
        assert_ne!(pair(&r, 1, 2).same, Some(false), "{times:?}");
    }
    // A silent track isn't called so for what didn't come.
    let r = checked(&without_frames(file!("silent.mkv"), 4800..5200));
    assert_eq!(why(&r, Finds::Silent, &[1]), Some(Reason::Damaged));
}

#[test]
fn sound_that_isnt_any_is_damage_and_no_failure() {
    for value in [f32::NAN, 3e38] {
        let samples: Vec<u8> = (0..48_000 * 3)
            .flat_map(|i| (if i % 97 == 0 { value } else { 0.1 }).to_le_bytes())
            .collect();
        let size = u32::try_from(samples.len()).unwrap();
        let wav = [
            b"RIFF".as_slice(),
            &(size + 36).to_le_bytes(),
            b"WAVEfmt ",
            &16u32.to_le_bytes(),
            // Float, one channel.
            &[3, 0, 1, 0],
            &48_000u32.to_le_bytes(),
            &(48_000u32 * 4).to_le_bytes(),
            &[4, 0, 32, 0],
            b"data",
            &size.to_le_bytes(),
            &samples,
        ]
        .concat();
        let r = checked(&wav);
        assert_eq!(r.audio[0].damaged, Some(true), "{value}");
        assert_eq!(why(&r, Finds::Silent, &[0]), Some(Reason::Damaged));
    }
}

#[test]
fn a_fragmented_film_whose_parts_dont_follow_on_isnt_a_short_one() {
    let file = file!("fragments.mp4");
    let whole = checked(file);
    assert_eq!(whole.audio[0].damaged, Some(false));
    let parts = all(file, *b"moof");
    let last = parts[parts.len() - 1];
    let r = checked(&zeroed(file, last - 4..last + 40));
    assert!(!good(&r));
    for cut in [file.len() - 1, last + 100, last + 2] {
        let r = checked(&file[..cut]);
        assert!(!good(&r), "{cut}");
    }
}

#[test]
fn a_film_that_starts_late_is_heard_at_the_same_places() {
    let file = file!("dubs.mkv");
    let mut report = pieria_probe::probe(file, &Limits::default()).unwrap();
    let length = Clock::of(&report).length_ms();
    assert!(length.is_some());
    for container in [Container::Matroska, Container::Mp4, Container::MpegTs] {
        let mut late = report.clone();
        late.container = container;
        let later = 30_000_000_000;
        late.start_ns = late.start_ns.map(|s| s + later);
        if container != Container::MpegTs {
            // These say when the film ends.
            late.duration_ns = late.duration_ns.map(|d| d + later as u64);
        }
        let clock = Clock::of(&late);
        assert_eq!(clock.length_ms(), length, "{container:?}");
        assert_eq!(clock.since(31_000), 1000);
    }
    // One whose length is no more than its start is as long as it says.
    report.start_ns = Some(i64::MAX);
    assert_eq!(Clock::of(&report).length_ms(), length);
}
