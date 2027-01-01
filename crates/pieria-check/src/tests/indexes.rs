//! Lines and indexes that are cut off, damaged, out of reach or claim far more than there is.

use super::lost::{CLUSTER, CUES, all, zeroed};
use super::*;

macro_rules! file {
    ($name:literal) => {
        include_bytes!(concat!("../../tests/files/", $name)).as_slice()
    };
}

const SEGMENT: [u8; 4] = [0x18, 0x53, 0x80, 0x67];

#[test]
fn lines_past_a_files_end_arent_missing_from_the_track() {
    let file = without_cues(file!("subtitles.mkv"));
    let size = file.len();
    for cut in [size * 3 / 10, size * 6 / 10, size * 9 / 10, size - 9] {
        let r = checked(&file[..cut]);
        for s in &r.subtitles {
            assert_ne!(s.after_start, Some(false), "{cut}");
            assert_ne!(s.dialogue, Some(false), "{cut}");
        }
        assert_eq!(why(&r, Finds::AfterStart, &[3]), Some(Reason::Missing));
    }
    // With the cues, before the clusters or not, those that point past the end say so.
    let r = checked(&file!("subtitles.mkv")[..size * 6 / 10]);
    assert_eq!(why(&r, Finds::AfterStart, &[3]), Some(Reason::Missing));
}

#[test]
fn damage_and_time_within_a_walk_still_give_a_report() {
    let file = without_cues(file!("subtitles.mkv"));
    let clusters = all(&file, CLUSTER);
    let middle = clusters[clusters.len() / 2];
    let r = checked(&zeroed(&file, middle..middle + 500));
    assert_eq!(why(&r, Finds::AfterStart, &[3]), Some(Reason::Damaged));
    assert!(r.subtitles[0].lines > 20, "those before it count");
    // A source so slow that the time ends somewhere in the header, the walk or the lines.
    let source = slow(&file, 30, u64::MAX);
    let mut timed = 0;
    for ms in (40..400).step_by(30) {
        let options = Options {
            max_time: Duration::from_millis(ms),
            ..Options::default()
        };
        let r = check(&source, &options, &Limits::default()).unwrap();
        holds_together(&r);
        timed += usize::from(why(&r, Finds::AfterStart, &[1]) == Some(Reason::Time));
    }
    assert!(timed > 0);
}

/// A Matroska file with its cues written `times` over.
fn many_cues(file: &[u8], times: usize) -> Vec<u8> {
    let at = *all(file, CUES).last().unwrap();
    let size = |at: usize| {
        let width = file[at].leading_zeros() as usize + 1;
        let first = u64::from(file[at]) & (0xFF >> width);
        let value = file[at + 1..at + width].iter();
        let value = value.fold(first, |v, &b| v << 8 | u64::from(b));
        (value as usize, width)
    };
    let (length, width) = size(at + 4);
    let body = &file[at + 4 + width..at + 4 + width + length];
    assert_eq!(at + 4 + width + length, file.len(), "nothing after them");
    let long = |n: usize| (n as u64 | 1 << 56).to_be_bytes();
    let mut out = file[..at + 4].to_vec();
    out.extend(long(length * times));
    out.extend(body.repeat(times));
    let segment = all(file, SEGMENT)[0] + 4;
    assert_eq!(size(segment).1, 8);
    let holds = out.len() - segment - 8;
    out[segment..segment + 8].copy_from_slice(&long(holds));
    out
}

#[test]
fn an_index_the_bytes_dont_reach_isnt_called_missing() {
    let file = many_cues(file!("subtitles.mkv"), 200);
    let whole = checked(&file);
    assert!(whole.subtitles.iter().all(|s| s.counted == Counted::Index));
    let mut without = 0;
    for most in (100_000..file.len() as u64 * 3).step_by(40_000) {
        let r = within(&file, most);
        for n in &r.not_told {
            assert_ne!(n.reason, Reason::NoIndex, "{most}");
        }
        let unread = r.subtitles.iter().any(|s| s.counted == Counted::Passages);
        without += usize::from(unread);
    }
    assert!(without > 0);
}

/// An MP4 box.
fn atom(kind: &[u8; 4], parts: &[&[u8]]) -> Vec<u8> {
    let body = parts.concat();
    let size = u32::try_from(body.len() + 8).unwrap().to_be_bytes();
    [&size, kind.as_slice(), &body].concat()
}

fn words(all: &[u32]) -> Vec<u8> {
    all.iter().flat_map(|n| n.to_be_bytes()).collect()
}

/// An MP4 file of `tracks` tracks of text, whose tables say each has `count` samples of `size`
/// bytes in the room one takes.
fn text_movie(tracks: u32, count: u32, size: u32) -> Vec<u8> {
    let matrix = words(&[0x1_0000, 0, 0, 0, 0x1_0000, 0, 0, 0, 0x4000_0000]);
    let hour = 3_600_000;
    let head = [
        words(&[0, 0, 0, 1000, hour, 0x1_0000]),
        vec![1, 0],
        vec![0; 10],
    ]
    .concat();
    let mvhd = atom(b"mvhd", &[&head, &matrix, &[0; 24], &words(&[tracks + 1])]);
    let entry = [
        vec![0; 6],
        vec![0, 1],
        vec![0; 4],
        vec![1, 0xFF],
        vec![0; 12],
    ]
    .concat();
    let fonts = atom(b"ftab", &[&[0, 1, 0, 1, 5], b"Serif"]);
    let style = [0, 0, 0, 0, 0, 1, 0, 18, 255, 255, 255, 255];
    let text = atom(b"tx3g", &[&entry, &style, &fonts]);
    let table = |kind, all: &[u32]| atom(kind, &[&words(all)]);
    let stbl = [
        atom(b"stsd", &[&words(&[0, 1]), &text]),
        table(b"stts", &[0, 1, count, 0]),
        table(b"stsc", &[0, 1, 1, count, 1]),
        table(b"stsz", &[0, size, count]),
        table(b"stco", &[0, 1, 8]),
    ]
    .concat();
    let url = atom(b"url ", &[&words(&[1])]);
    let dinf = atom(b"dinf", &[&atom(b"dref", &[&words(&[0, 1]), &url])]);
    let minf = [table(b"nmhd", &[0]), dinf, atom(b"stbl", &[&stbl])].concat();
    let language = [0x55, 0xC4, 0, 0];
    let mdia = [
        atom(b"mdhd", &[&words(&[0, 0, 0, 1000, hour]), &language]),
        atom(b"hdlr", &[&words(&[0, 0]), b"sbtl", &[0; 13]]),
        atom(b"minf", &[&minf]),
    ]
    .concat();
    let traks: Vec<Vec<u8>> = (1..=tracks)
        .map(|id| {
            let head = words(&[3, 0, 0, id, 0, hour, 0, 0, 0, 0]);
            let tkhd = atom(b"tkhd", &[&head, &matrix, &words(&[0, 0])]);
            atom(b"trak", &[&tkhd, &atom(b"mdia", &[&mdia])])
        })
        .collect();
    let ftyp = atom(b"ftyp", &[b"isom", &words(&[0]), b"isom"]);
    [
        ftyp,
        atom(b"moov", &[&mvhd, &traks.concat()]),
        atom(b"mdat", &[&[0; 64]]),
    ]
    .concat()
}

/// A file with room behind it for whatever its tables say: zeros.
struct Roomy(Vec<u8>);

impl Source for Roomy {
    fn size(&self) -> Option<u64> {
        Some(1 << 50)
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        buf.fill(0);
        let _ = self.0.as_slice().read_at(offset, buf)?;
        Ok(buf.len())
    }
}

#[test]
fn tables_that_claim_billions_of_lines_take_no_time() {
    for (tracks, count, size) in [(1, 20_000_000, 9), (1, u32::MAX, 1), (40, u32::MAX, 9)] {
        let file = Roomy(text_movie(tracks, count, size));
        let r = check(&file, &Options::default(), &Limits::default()).unwrap();
        assert_eq!(r.subtitles.len(), tracks as usize);
        // Four thousand million of them took minutes, and 90 bytes each.
        assert!(r.elapsed_ms < 5000, "{}", r.elapsed_ms);
        let lines: u64 = r.subtitles.iter().map(|s| s.lines).sum();
        assert!(lines <= 1 << 18);
        for s in &r.subtitles {
            assert_eq!(
                why(&r, Finds::AfterStart, &[s.stream]),
                Some(Reason::TooMany)
            );
        }
    }
    // What is past the file's end isn't there.
    let r = checked(&text_movie(1, 100, 9));
    assert_eq!(why(&r, Finds::AfterStart, &[0]), Some(Reason::Missing));
}
