mod bound;
mod carried;
mod drift;
mod low;
mod lpc;
mod noise;
mod runs;
pub(super) mod samples;
mod second;
mod stereo;
mod writer;

use pieria_core::Error;

use super::LbrDecoder;
use super::bits::Lsb;
use super::tables::{
    AMPLITUDE, AMPLITUDE_DIFF, DIST_0, DIST_1, DIST_2, DIST_3, DIST_4, amplitude, phase_difference,
};
use writer::{Tone, chunk, frame_chunk, group, header, scale_factors, substream};

/// 5.1 with an embedded stereo downmix and an LFE channel, no band limit: seven coded channels.
const FIVE_ONE: (u8, u16, u8) = (12, 0x000f, 0x36);

/// Each code of `table` from row `row`, and its value.
fn codes(table: &[(u8, u8)], row: usize, prefix: &str, out: &mut Vec<(String, u8)>) {
    let (a, b) = table[row];
    if a == 0xFF {
        out.push((prefix.to_string(), b));
        return;
    }
    codes(table, row + usize::from(a), &format!("{prefix}0"), out);
    codes(table, row + usize::from(b), &format!("{prefix}1"), out);
}

#[test]
fn code_tables_are_complete_prefix_codes() {
    for table in [
        &DIST_0[..],
        &DIST_1,
        &DIST_2,
        &DIST_3,
        &DIST_4,
        &AMPLITUDE,
        &AMPLITUDE_DIFF,
    ] {
        let mut all = Vec::new();
        codes(table, 1, "", &mut all);
        let kraft: f64 = all.iter().map(|(c, _)| 0.5f64.powi(c.len() as i32)).sum();
        assert!((kraft - 1.0).abs() < 1e-12);
        // One escape each.
        assert_eq!(all.iter().filter(|(_, b)| *b == 0).count(), 1);
        for (code, b) in &all {
            let mut w = writer::Lsb::default();
            w.code(code);
            w.escape(5);
            let bytes = w.bytes();
            let value = Lsb::new(&bytes).code(table).unwrap();
            assert_eq!(value, if *b == 0 { 5 } else { u32::from(*b) - 1 });
        }
    }
}

#[test]
fn phase_differences_read_as_measured() {
    for (code, want) in [
        ("01", 0),
        ("00", 1),
        ("11", 7),
        ("1000", 2),
        ("1001", 6),
        ("1011", 3),
        ("10100", 5),
        ("101010", 4),
    ] {
        let mut w = writer::Lsb::default();
        w.code(code);
        w.code("1");
        let bytes = w.bytes();
        let mut r = Lsb::new(&bytes);
        assert_eq!(phase_difference(&mut r).unwrap(), want);
        assert_eq!(r.bit().unwrap(), 1, "{code} took the wrong length");
    }
    let mut w = writer::Lsb::default();
    w.code("101011");
    w.escape(6);
    assert_eq!(phase_difference(&mut Lsb::new(&w.bytes())).unwrap(), 6);
}

#[test]
fn amplitudes_step_by_3_db_from_level_2() {
    let scale = (1u32 << 25) as f32;
    assert_eq!(amplitude(0), None);
    assert_eq!(amplitude(56), None);
    assert_eq!(amplitude(1).unwrap() * scale, 0.374_461_7);
    assert_eq!(amplitude(2).unwrap() * scale, 0.593_75);
    assert_eq!(amplitude(8).unwrap() * scale, 4.75);
    let ratio = amplitude(21).unwrap() / amplitude(20).unwrap();
    assert!((ratio - std::f32::consts::SQRT_2).abs() < 1e-6);
}

/// One frame of the crafted stream.
fn frame(init: Option<(u8, u16, u8)>, children: &[Vec<u8>], checksum: bool) -> Vec<u8> {
    let asset = [header(init), frame_chunk(children, checksum)].concat();
    substream(&asset)
}

fn tone(position: u32, frequency: u32, main: u32, level: u32, phase: u32) -> Tone {
    Tone {
        position,
        frequency,
        main,
        level,
        phase,
        others: Vec::new(),
    }
}

/// The crafted stream: tones in all five groups on both output channels and on others, with
/// secondary channels, escaped codes, low lines folding back, scale factors, levels at the
/// ends of the range and past them, a sync-only header, both frame chunk forms, the longest
/// base functions sounding on through frames without tones, every phase difference and a
/// frequency step of 3 where they are heard, and level 1 alone.
pub(crate) fn crafted() -> Vec<u8> {
    let scale = chunk(0x0e, &scale_factors([3, 5, 7, 9, 11, 2]), false);
    let mut out = Vec::new();
    // Frame 0: every group, both channels.
    let mut a = tone(0, 41, 0, 20, 3);
    a.others = vec![(1, 2, 5, false), (3, 1, 2, false)];
    let mut b = tone(0, 160, 1, 25, 6);
    b.others = vec![(0, 4, 0, false), (6, 0, 4, false)];
    let groups0 = [
        group(
            0,
            &[
                a.clone(),
                tone(3, 9, 1, 18, 1),
                tone(9, 120, 0, 24, 7),
                tone(15, 150, 4, 30, 0),
            ],
            7,
        ),
        group(1, &[tone(0, 3, 0, 22, 2), b, tone(7, 90, 1, 17, 4)], 7),
        group(2, &[tone(1, 5, 1, 26, 5), tone(2, 450, 0, 21, 3)], 7),
        group(3, &[tone(0, 17, 0, 23, 1), tone(1, 700, 1, 19, 6)], 7),
        group(4, &[tone(0, 1, 1, 20, 0), tone(0, 1500, 0, 18, 2)], 7),
    ];
    let mut kids = vec![scale.clone()];
    kids.extend(
        (0u8..)
            .zip(&groups0)
            .map(|(g, d)| chunk(0x17 + g, d, g == 4)),
    );
    out.extend(frame(Some(FIVE_ONE), &kids, true));
    // Frame 1: a sync-only header; escaped amplitudes and phase differences, levels 1 and 55
    // and past them, a secondary channel at or below level 0; no scale factors.
    let mut c = tone(0, 77, 0, 1, 2);
    c.others = vec![(1, 0, 3, true)];
    let mut d = tone(0, 300, 1, 55, 7);
    d.others = vec![(0, 60, 1, false)];
    let mut e = tone(1, 33, 0, 30, 4);
    e.others = vec![(1, 30, 2, false), (2, 5, 9, true)];
    let groups1 = [
        group(1, &[c, d, tone(0, 330, 0, 56, 0), e], 7),
        group(2, &[tone(3, 250, 1, 40, 1)], 7),
    ];
    let kids = vec![
        chunk(0x18, &groups1[0], false),
        chunk(0x19, &groups1[1], false),
    ];
    out.extend(frame(None, &kids, false));
    // Frame 2: a chunk the tonal part doesn't read, and a group whose positions a jump of 8
    // uses up.
    let kids = vec![
        scale.clone(),
        chunk(
            0x17,
            &group(0, &[tone(0, 50, 0, 30, 0), tone(12, 80, 1, 30, 0)], 7),
            false,
        ),
        chunk(0x1a, &group(3, &[tone(0, 600, 1, 22, 3)], 7), false),
        chunk(0x0a, &[0x55; 9], false),
    ];
    out.extend(frame(Some(FIVE_ONE), &kids, false));
    // Frames 3 to 7: one long tone, then nothing, so it sounds on through them.
    let kids = vec![
        scale,
        chunk(0x1b, &group(4, &[tone(0, 2000, 0, 19, 5)], 7), false),
    ];
    out.extend(frame(Some(FIVE_ONE), &kids, true));
    for _ in 0..4 {
        out.extend(frame(Some(FIVE_ONE), &[], true));
    }
    // Frame 8: every phase difference but 0 and 5 on the right channel, each its own tone, and
    // frequency steps of 3 (a tone 1 line above the one before).
    let mut tones = Vec::new();
    for (position, turn) in (0u32..).zip([1, 2, 3, 4, 6, 7]) {
        let mut t = tone(position, 60 + 20 * position, 0, 28, 2);
        t.others = vec![(1, 0, turn, false)];
        tones.push(t);
        tones.push(tone(position, 62 + 20 * position, 1, 26, 5));
    }
    let kids = vec![chunk(0x18, &group(1, &tones, 7), false)];
    out.extend(frame(Some(FIVE_ONE), &kids, false));
    // Frame 9: level 1 alone, then a frame for its tail.
    let kids = vec![chunk(0x19, &group(2, &[tone(0, 150, 0, 1, 3)], 7), false)];
    out.extend(frame(Some(FIVE_ONE), &kids, false));
    out.extend(frame(Some(FIVE_ONE), &[], false));
    out
}

/// Writes the crafted stream into the folder `PIERIA_WRITE_CRAFTED` names, for `make.sh`, and
/// checks that the one committed is what the writer makes.
#[test]
fn crafted_lbr_file_is_current() {
    let name = "lbr-tonal.dtshd";
    let data = crafted();
    if let Some(out) = std::env::var_os("PIERIA_WRITE_CRAFTED") {
        std::fs::write(std::path::Path::new(&out).join(name), &data).unwrap();
    } else {
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files");
        assert!(
            std::fs::read(folder.join(name)).unwrap() == data,
            "{name} differs"
        );
    }
}

#[test]
fn refuses_what_was_not_measured() {
    let refused = |init| {
        let data = frame(Some(init), &[], false);
        matches!(
            LbrDecoder::new().decode(&data),
            Err(Error::Unsupported { .. })
        )
    };
    assert!(!refused(FIVE_ONE));
    assert!(refused((11, 0x000f, 0x36)), "24 kHz");
    assert!(refused((12, 0x000f, 0x16)), "no stereo downmix");
    assert!(refused((12, 0x000f, 0x76)), "a multichannel downmix too");
    assert!(refused((12, 0x000f, 0x2a)), "band limited");
    assert!(refused((12, 0x0002, 0x36)), "two full-band channels");
    assert!(refused((12, 0x003f, 0x36)), "seven");
}

#[test]
fn a_sync_only_header_needs_one_that_sets_the_decoder_up() {
    let data = frame(None, &[], false);
    assert!(matches!(
        LbrDecoder::new().decode(&data),
        Err(Error::Invalid { .. })
    ));
}

#[test]
fn frames_are_complete_and_take_their_bytes() {
    let data = crafted();
    let mut decoder = LbrDecoder::new();
    let (mut at, mut frames) = (0, 0);
    while at < data.len() {
        let (frame, len) = decoder.decode(&data[at..]).unwrap();
        assert!(frame.complete);
        assert_eq!((frame.audio.channels, frame.audio.len), (2, 4096));
        at += len;
        frames += 1;
    }
    assert_eq!(frames, 11);
    assert!(matches!(
        LbrDecoder::new().decode(&data[..data.len() / 20]),
        Err(Error::Truncated { .. })
    ));
}

#[test]
fn a_group_cut_short_keeps_the_tones_before_the_cut() {
    let whole = group(0, &[tone(0, 50, 0, 30, 0), tone(4, 80, 1, 30, 0)], 7);
    let decode = |data: &[u8]| {
        let kids = vec![chunk(0x17, data, false)];
        let stream = frame(Some(FIVE_ONE), &kids, false);
        let mut decoder = LbrDecoder::new();
        let (f, _) = decoder.decode(&stream).unwrap();
        (
            f.audio.channel(0).unwrap().to_vec(),
            f.audio.channel(1).unwrap().to_vec(),
        )
    };
    let (left, right) = decode(&whole);
    let (cut_left, cut_right) = decode(&whole[..whole.len() / 2]);
    // ffmpeg's floor of noise sounds in every frame without grid 1, the same in each: the group
    // of no tones gives it alone.
    let (_, floor_right) = decode(&[]);
    assert_eq!(left, cut_left);
    assert!(right != floor_right && cut_right == floor_right);
}
