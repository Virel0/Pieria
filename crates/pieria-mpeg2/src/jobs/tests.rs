//! The jobs of whole streams, carried out by a stand-in for a GPU that keeps frames in slots and
//! decodes each job with this crate's own slice decoder: its frames must be [`Decoder`]'s.

use std::sync::Arc;

use pieria_core::Limits;

use super::*;
use crate::Picture;
use crate::frame::{Params, Planes, RowInfo};
use crate::headers::Matrices;
use crate::picture::SliceRef;
use crate::tables::SCAN;
use crate::tests::synthetic;

fn file(name: &str) -> Vec<u8> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name);
    std::fs::read(path).unwrap()
}

/// A frame put out: its tag, and its samples as displayed.
type Shown = (Option<u64>, Vec<u8>);

fn samples(p: &Picture<'_>) -> Shown {
    let planes = (0..3).flat_map(|i| p.lines(i).flatten().copied());
    (p.tag, planes.collect())
}

/// What [`Decoder`] makes of `data`, a picture's bytes pushed at a time.
fn decoded(data: &[u8]) -> Vec<Shown> {
    let mut d = Decoder::new(Limits::default());
    let mut out = Vec::new();
    for (n, piece) in (0..).zip(pieces(data)) {
        d.set_tag(Some(n));
        d.push(piece, &mut |p| out.push(samples(p))).unwrap();
    }
    d.finish(&mut |p| out.push(samples(p))).unwrap();
    out
}

fn pieces(data: &[u8]) -> impl Iterator<Item = &[u8]> {
    data.chunks(301)
}

/// The steps `data` comes to.
fn steps(data: &[u8]) -> (Vec<Step>, Stats) {
    let mut s = Stream::new(&Limits::default());
    let mut steps = Vec::new();
    for (n, piece) in (0..).zip(pieces(data)) {
        s.set_tag(Some(n));
        s.push(piece, &mut steps).unwrap();
    }
    s.finish(&mut steps).unwrap();
    (steps, s.stats())
}

fn jobs(steps: &[Step]) -> Vec<&Job> {
    let jobs = steps.iter().filter_map(|s| match s {
        Step::Decode(job) => Some(&**job),
        Step::Output { .. } => None,
    });
    jobs.collect()
}

/// The stand-in's slots.
#[derive(Default)]
struct Gpu {
    slots: [Option<Arc<Planes>>; SLOTS as usize],
    size: (usize, usize),
}

impl Gpu {
    fn decode(&mut self, job: &Job) {
        let s = &job.sequence;
        let (width, height) = (s.coded_width() as usize, s.coded_height() as usize);
        if job.starts {
            self.slots = [None, None, None];
        }
        let slot = usize::from(job.slot);
        let limits = Limits::default();
        let own = job.second_field.then(|| self.slots[slot].clone().unwrap());
        let mut planes = match &own {
            Some(first) => (**first).clone(),
            None => Planes::new(width, height, ChromaFormat::Yuv420, &limits).unwrap(),
        };
        let mut matrices = Matrices::default();
        for (m, sent) in matrices.0.iter_mut().zip(&job.matrices) {
            for (&w, &place) in sent.iter().zip(&SCAN[0]) {
                m[usize::from(place)] = w;
            }
        }
        let params = Params {
            kind: job.kind,
            coding: job.coding,
            chroma: ChromaFormat::Yuv420,
            matrices,
            mb_width: width / 16,
            mb_rows: s.mb_rows(job.coding.structure),
            second_field: job.second_field,
            extended_rows: s.height > 2800,
            mpeg1: None,
        };
        let held = |slot: Option<u8>| match slot {
            // A P-field with no frame before refers to its own.
            Some(s) if s == job.slot => None,
            Some(s) => Some(self.slots[usize::from(s)].clone().expect("a frame decoded")),
            None => None,
        };
        let (forward, backward) = (held(job.forward), held(job.backward));
        let slices: Vec<SliceRef> = job
            .slices
            .iter()
            .map(|s| {
                let (start, end) = (s.offset as usize, (s.offset + s.size) as usize);
                assert_eq!(job.data[start..start + 3], [0, 0, 1]);
                SliceRef {
                    code: job.data[start + 3],
                    start: start + 4,
                    end,
                }
            })
            .collect();
        let picture = crate::rows::Picture {
            params: &params,
            refs: [forward.as_ref(), backward.as_ref(), own.as_ref()],
            slices: &slices,
            data: &job.data,
        };
        let mut rows = vec![RowInfo::default(); params.mb_rows];
        crate::rows::rows(None, &picture, &mut planes, &mut rows).unwrap();
        for row in &rows {
            assert_eq!(row.errors, 0);
            assert!(row.decoded.iter().all(|&d| d), "a macroblock in no slice");
        }
        self.slots[slot] = Some(Arc::new(planes));
        self.size = (s.width as usize, s.height as usize);
    }

    fn show(&self, slot: u8) -> Vec<u8> {
        let planes = self.slots[usize::from(slot)].as_ref().unwrap();
        let (w, h) = self.size;
        let sizes = [
            (w, h),
            (w.div_ceil(2), h.div_ceil(2)),
            (w.div_ceil(2), h.div_ceil(2)),
        ];
        let mut out = Vec::new();
        for (plane, (w, h)) in sizes.into_iter().enumerate() {
            for line in planes.data[plane].chunks(planes.width[plane]).take(h) {
                out.extend_from_slice(&line[..w]);
            }
        }
        out
    }
}

/// What the stand-in makes of `steps`.
fn carried_out(steps: &[Step]) -> Vec<Shown> {
    let mut gpu = Gpu::default();
    let mut out = Vec::new();
    for step in steps {
        match step {
            Step::Decode(job) => gpu.decode(job),
            &Step::Output { slot, order, tag } => {
                assert_eq!(order as usize, out.len());
                out.push((tag, gpu.show(slot)));
            }
        }
    }
    out
}

fn same(data: &[u8], what: &str) -> Stats {
    let (steps, stats) = steps(data);
    let (got, want) = (carried_out(&steps), decoded(data));
    assert_eq!(got.len(), want.len(), "{what}: frames");
    for (n, (got, want)) in got.iter().zip(&want).enumerate() {
        assert!(got == want, "{what}: frame {n}");
    }
    stats
}

/// Where each picture's bytes start in `data`: its header's start code, or its sequence's.
fn starts(data: &[u8]) -> Vec<usize> {
    let codes: Vec<(usize, u8)> = data
        .windows(4)
        .enumerate()
        .filter(|(_, w)| w[..3] == [0, 0, 1] && matches!(w[3], 0 | 0xB3 | 0xB8))
        .map(|(at, w)| (at, w[3]))
        .collect();
    let mut out = Vec::new();
    let mut opened = None;
    for (at, code) in codes {
        let from = *opened.get_or_insert(at);
        if code == 0 {
            out.push(from);
            opened = None;
        }
    }
    out
}

/// `data` without its slices whose place in the stream `lost` takes, counted from 0.
fn without(data: &[u8], lost: impl Fn(usize) -> bool) -> Vec<u8> {
    let mut out = Vec::new();
    let mut count = 0;
    let mut at = 0;
    while at < data.len() {
        let next = crate::decoder::find_start(data, at + 1).unwrap_or(data.len());
        let slice = matches!(data.get(at + 3), Some(1..=0xAF));
        if !(slice && lost(count)) {
            out.extend_from_slice(&data[at..next]);
        }
        count += usize::from(slice);
        at = next;
    }
    out
}

#[test]
fn whole_streams_come_to_the_decoders_frames() {
    for name in [
        "progressive",
        "interlaced",
        "alternate",
        "odd",
        "odd-49x37",
        "fields",
    ] {
        let stats = same(&file(&format!("{name}.m2v")), name);
        assert_eq!((stats.damaged_slices, stats.concealed), (0, 0), "{name}");
    }
    for seed in 0..8 {
        let stats = same(&synthetic(seed, false), "fields and frames");
        assert_eq!((stats.damaged_slices, stats.concealed), (0, 0));
    }
}

#[test]
fn a_stream_of_two_sizes_starts_over_at_the_second() {
    let mut data = file("interlaced.m2v");
    let first = jobs(&steps(&data).0).len();
    data.extend(file("odd-49x37.m2v"));
    same(&data, "two sizes");
    let (steps, _) = steps(&data);
    let starting: Vec<usize> = jobs(&steps)
        .iter()
        .enumerate()
        .filter_map(|(n, j)| j.starts.then_some(n))
        .collect();
    assert_eq!(starting, [0, first]);
}

#[test]
fn every_picture_names_the_references_its_kind_has() {
    // Whole, begun at each picture in turn (so in open groups, and between a frame's fields), and
    // with each picture in turn lost.
    for data in [
        file("progressive.m2v"),
        file("interlaced.m2v"),
        file("fields.m2v"),
        synthetic(3, false),
    ] {
        let starts = starts(&data);
        let header = &data[..starts[1]];
        let mut cuts = vec![data.clone()];
        for (n, &at) in starts.iter().enumerate().skip(1) {
            let end = starts.get(n + 1).copied().unwrap_or(data.len());
            cuts.push([header, &data[at..]].concat());
            cuts.push([&data[..at], &data[end..]].concat());
        }
        for cut in cuts {
            let (steps, _) = steps(&cut);
            let mut held = [false; SLOTS as usize];
            for job in jobs(&steps) {
                assert_eq!(job.forward.is_some(), job.kind != PictureType::I);
                assert_eq!(job.backward.is_some(), job.kind == PictureType::B);
                for slot in [job.forward, job.backward].into_iter().flatten() {
                    let own = slot == job.slot && job.second_field;
                    assert!(held[usize::from(slot)], "a frame never decoded");
                    assert!(own || slot != job.slot, "a frame being decoded");
                }
                assert!(!job.second_field || held[usize::from(job.slot)]);
                held[usize::from(job.slot)] = true;
            }
        }
    }
}

#[test]
fn rows_no_slice_covers_are_made_up_as_the_decoder_conceals_them() {
    for data in [
        file("progressive.m2v"),
        file("interlaced.m2v"),
        file("fields.m2v"),
        synthetic(5, false),
    ] {
        // Past the first pictures, so no I-picture before the first P loses any.
        let slices = data
            .windows(4)
            .filter(|w| w[..3] == [0, 0, 1] && matches!(w[3], 1..=0xAF))
            .count();
        let lossy = without(&data, |n| n > slices / 2 && n % 5 == 0);
        let (steps, stats) = steps(&lossy);
        assert!(stats.concealed > 0);
        let got = carried_out(&steps);
        assert_eq!(got.len(), decoded(&lossy).len());
    }
}

#[test]
fn a_predicted_picture_missing_rows_shows_what_the_decoder_shows() {
    let data = synthetic(7, false);
    let starts = starts(&data);
    // The second frame is two P-fields: its first loses its second row.
    let p = starts[2];
    let before = data[..p]
        .windows(4)
        .filter(|w| w[..3] == [0, 0, 1] && matches!(w[3], 1..=0xAF))
        .count();
    let lossy = without(&data, |n| n == before + 1);
    let stats = same(&lossy, "a row lost");
    assert_eq!(stats.concealed, 6);
}

#[test]
fn a_field_that_never_came_is_made_up() {
    let data = synthetic(2, false);
    let starts = starts(&data);
    // Without the second field of the second frame, and of the B-frame after it.
    for lost in [3, 5] {
        let cut = [&data[..starts[lost]], &data[starts[lost + 1]..]].concat();
        let stats = same(&cut, "a field lost");
        assert_eq!(stats.concealed, 12, "picture {lost}");
    }
}

#[test]
fn slices_out_of_order_and_unreadable_are_left_out() {
    let data = file("progressive.m2v");
    let first = data.windows(4).position(|w| w == [0, 0, 1, 1]).unwrap();
    let second = data.windows(4).position(|w| w == [0, 0, 1, 2]).unwrap();
    let whole = steps(&data).0;
    // The first row again after the second, and a slice of quantiser_scale_code 0.
    let third = data[second + 4..]
        .windows(3)
        .position(|w| w == [0, 0, 1])
        .unwrap()
        + second
        + 4;
    let again = [&data[..third], &data[first..second], &data[third..]].concat();
    let (got, stats) = steps(&again);
    assert_eq!(stats.damaged_slices, 1);
    assert_eq!(jobs(&got)[0].slices, jobs(&whole)[0].slices);
    let mut zero = data.clone();
    zero[second + 4] &= 0x07;
    let (got, stats) = steps(&zero);
    assert_eq!(stats.damaged_slices, 1);
    let row = jobs(&got)[0].sequence.coded_width() / 16;
    assert_eq!(stats.concealed, u64::from(row));
}

/// `progressive.m2v` with the bytes of its first picture's second slice, in 64 by 48, put in place of
/// its own: the steps' statistics, and that picture's job.
fn with_second_slice(bytes: &[u8]) -> (Stats, Job) {
    let data = file("progressive.m2v");
    let at = data.windows(4).position(|w| w == [0, 0, 1, 2]).unwrap() + 4;
    let end = at + data[at..].windows(3).position(|w| w == [0, 0, 1]).unwrap();
    let (steps, stats) = steps(&[&data[..at], bytes, &data[end..]].concat());
    (stats, jobs(&steps)[0].clone())
}

/// The row is made up whole in place of a slice left out.
fn left_out((stats, job): (Stats, Job)) {
    assert_eq!((stats.damaged_slices, stats.concealed), (1, 4));
    let rows: Vec<_> = job.slices.iter().map(|s| (s.row, s.column)).collect();
    assert_eq!(rows, [(0, 0), (1, 0), (2, 0)]);
}

#[test]
fn a_slice_that_starts_past_the_right_edge_is_left_out() {
    // quantiser_scale_code 1, no extra bits, macroblock_address_increment 5 (Table B.1: 0010), in a
    // row of four macroblocks, and bytes enough after it.
    left_out(with_second_slice(&[0b0000_1000, 0b1011_1111, 0xFF, 0xFF]));
}

#[test]
fn a_slice_that_ends_in_its_first_address_is_left_out() {
    // quantiser_scale_code 1, no extra bits, and the first two bits of 010, an increment of 3,
    // which the zeros read past the end would complete.
    left_out(with_second_slice(&[0b0000_1001]));
}

#[test]
fn a_picture_of_reserved_f_codes_is_made_up_whole() {
    let mut data = file("progressive.m2v");
    let starts = starts(&data);
    let coding = data[starts[1]..]
        .windows(4)
        .position(|w| w == [0, 0, 1, 0xB5])
        .unwrap();
    // f_code[0][0] of the second picture, a P-picture: 12 is reserved.
    let at = starts[1] + coding + 4;
    data[at] = data[at] & 0xF0 | 12;
    let (steps, stats) = steps(&data);
    let job = jobs(&steps)[1];
    assert_ne!(job.kind, PictureType::I);
    assert!(vectors_read(job.kind, &job.coding));
    let macroblocks = job.sequence.coded_width() * job.sequence.coded_height() / 256;
    assert_eq!(stats.concealed, u64::from(macroblocks));
    carried_out(&steps);
}

#[test]
fn refuses_other_than_420() {
    let mut s = Stream::new(&Limits::default());
    let refused = s.push(&file("yuv422.m2v"), &mut Vec::new());
    assert!(matches!(refused, Err(Error::Unsupported { .. })));
}

mod checked;
