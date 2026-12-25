//! Transport streams as recordings leave them: started part way through a group of pictures,
//! headers given once, and a clock that starts again.

use super::*;
use crate::testing::saved;

const VIDEO_PID: u16 = 0x100;

/// The committed test file `name` with `edit` run over each of the video's TS packets, given
/// the number of the PES packet it's part of; one it says no to is left out.
fn edited(name: &str, mut edit: impl FnMut(usize, &mut [u8]) -> bool) -> Vec<u8> {
    let files = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    let ts = std::fs::read(files.join(name)).unwrap();
    let mut begun = 0;
    let mut out = Vec::new();
    for packet in ts.as_chunks::<188>().0 {
        let mut packet = *packet;
        let pid = u16::from_be_bytes([packet[1] & 0x1F, packet[2]]);
        if pid == VIDEO_PID {
            begun += usize::from(packet[1] & 0x40 != 0);
            if !edit(begun - 1, &mut packet) {
                continue;
            }
        }
        out.extend_from_slice(&packet);
    }
    out
}

/// Moves a presentation or decoding time of 33 bits in 5 bytes (H.222.0, 2.4.3.7) by `ticks`.
fn shift(field: &mut [u8], ticks: i64) {
    let bits = |b: u8, shift: u32| i64::from(b) << shift;
    let time = bits(field[0] >> 1 & 7, 30)
        + bits(field[1], 22)
        + bits(field[2] >> 1, 15)
        + bits(field[3], 7)
        + bits(field[4] >> 1, 0)
        + ticks;
    field[0] = field[0] & 0xF1 | ((time >> 30) as u8 & 7) << 1;
    field[1] = (time >> 22) as u8;
    field[2] = ((time >> 15) as u8) << 1 | 1;
    field[3] = (time >> 7) as u8;
    field[4] = (time as u8) << 1 | 1;
}

/// Moves the times of the PES packet that starts in `packet`, if one does.
fn moved(packet: &mut [u8], ticks: i64) {
    if packet[1] & 0x40 == 0 {
        return;
    }
    let at = packet
        .windows(4)
        .position(|w| w == [0, 0, 1, 0xE0])
        .unwrap();
    let flags = packet[at + 7];
    if flags & 0x80 != 0 {
        shift(&mut packet[at + 9..at + 14], ticks);
    }
    if flags & 0x40 != 0 {
        shift(&mut packet[at + 14..at + 19], ticks);
    }
}

#[test]
fn mpeg2_that_starts_part_way_through_a_group_starts_at_the_first_sequence_header() {
    let name = "mpeg2-open-gop-176x144.ts";
    let whole = saved("recording-whole.ts", &edited(name, |_, _| true));
    let (full, ..) = decoded_on_the_processor(std::path::Path::new(&*whole));
    // Without the first I-picture and the two pictures stored after it.
    let late = saved("recording-late.ts", &edited(name, |n, _| n >= 3));
    let (got, _, ended) = decoded_on_the_processor(std::path::Path::new(&*late));
    // The next I-picture is picture 9, whose group is open.
    assert_eq!(ended, Ok(15));
    assert_eq!(got, full[9..]);
}

#[test]
fn a_later_run_reads_from_a_keyframe_with_the_sequences_headers() {
    let name = "mpeg2-open-gop-176x144.ts";
    // The first sequence header and extension kept, the others made user data.
    let once = edited(name, |n, packet| {
        for at in 0..packet.len() - 4 {
            let sequence = packet[at + 3] == 0xB3 || packet[at + 3..].starts_with(&[0xB5, 0x14]);
            if n > 0 && packet[at..].starts_with(&[0, 0, 1]) && sequence {
                packet[at + 3] = 0xB2;
            }
        }
        true
    });
    let once = saved("recording-headers-once.ts", &once);
    let path = std::path::Path::new(&*once);
    let (full, _, ended) = decoded_on_the_processor(path);
    assert_eq!(ended, Ok(24));
    for n in [3, 9, 14, 15, 23] {
        let (later, _, ended) = decoded_from(path, Some(full[n].0));
        assert_eq!(ended, Ok(24), "from picture {n}");
        assert_eq!(later, full, "from picture {n}");
    }
}

#[test]
fn a_clock_that_jumps_back_is_refused_with_status_4() {
    // The second keyframe and all after it 0.3 s sooner, as where two recordings are joined.
    for (name, from) in [
        ("h264-pyramid-176x144.ts", 12),
        ("mpeg2-open-gop-176x144.ts", 9),
    ] {
        let joined = edited(name, |n, packet| {
            if n >= from {
                moved(packet, -27_000);
            }
            true
        });
        let joined = saved("recording-joined.ts", &joined);
        let (got, _, ended) = decoded_on_the_processor(std::path::Path::new(&*joined));
        let (code, message) = ended.unwrap_err();
        assert_eq!(code, 4, "{name}");
        assert!(message.contains("jumps back"), "{name}: {message}");
        assert!(!got.is_empty(), "{name}");
        assert!(got.windows(2).all(|p| p[0].0 < p[1].0), "{name}");
    }
}

#[test]
fn a_clock_that_ends_before_it_starts_is_refused_whichever_segment_a_run_starts_at() {
    let joined = edited("h264-pyramid-176x144.ts", |n, packet| {
        moved(packet, if n >= 12 { 0 } else { 900_000 });
        true
    });
    let joined = saved("recording-restarted.ts", &joined);
    for run in ["--starts 0", "--starts 0,2000000000 --from 1"] {
        let out = std::env::temp_dir().join(format!("pieria-restarted-{}", std::process::id()));
        let args = format!("--video 0 {run} --codec h264");
        let args: Vec<OsString> = [(*joined).to_owned(), out.clone().into()]
            .into_iter()
            .chain(args.split(' ').map(OsString::from))
            .collect();
        let refused = transcode(&options::options(&args).unwrap()).unwrap_err();
        assert_eq!(refused.code, 4, "{run}");
        assert!(
            refused.message.contains("jumps back"),
            "{}",
            refused.message
        );
        assert!(!out.exists(), "{run}");
    }
}

#[test]
fn each_picture_is_told_with_its_shape_in_the_source() {
    // From the second group on, a 4:3 picture in place of square pixels: the aspect code of the
    // sequence header, four bits after its start code and size.
    let changed = edited("mpeg2-open-gop-176x144.ts", |n, packet| {
        for at in 0..packet.len() - 8 {
            if n >= 9 && packet[at..].starts_with(&[0, 0, 1, 0xB3]) {
                packet[at + 7] = packet[at + 7] & 0x0F | 0x20;
            }
        }
        true
    });
    let changed = saved("recording-shapes.ts", &changed);
    let shapes = std::cell::RefCell::new(Vec::new());
    let seen = |shape| shapes.borrow_mut().push(shape);
    let (got, _, ended) = decoded_seeing(std::path::Path::new(&*changed), None, Some(&seen));
    assert_eq!(ended, Ok(24));
    let shapes = shapes.into_inner();
    assert_eq!(shapes.len(), got.len());
    let size = [176, 144];
    let first = shapes
        .iter()
        .take_while(|s| **s == Some((size, [1, 1])))
        .count();
    // The changed group starts at the 14th picture stored, all of those before it shown sooner.
    assert_eq!(first, 13);
    let after = Some((size, [12, 11]));
    assert!(shapes[first..].iter().all(|s| *s == after), "{shapes:?}");
}
