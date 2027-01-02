//! Transport streams that lost packets, or whose clock starts over.

use std::ops::Range;

use super::*;

macro_rules! file {
    ($name:literal) => {
        include_bytes!(concat!("../../tests/files/", $name)).as_slice()
    };
}

/// `file`, a transport stream, without the packets of its first audio track whose time is within
/// these ms from its start.
fn without_packets(file: &[u8], times: Range<u64>) -> Vec<u8> {
    let report = pieria_probe::probe(file, &Limits::default()).unwrap();
    let pid = report.streams[1].id as u16;
    let start = report.start_ns.unwrap() as u64 / 1_000_000;
    let mut out = file.to_vec();
    let mut inside = false;
    for packet in out.as_chunks_mut::<188>().0 {
        if u16::from(packet[1] & 0x1F) << 8 | u16::from(packet[2]) != pid {
            continue;
        }
        if packet[1] & 0x40 != 0 {
            let skip = if packet[3] & 0x20 == 0 {
                4
            } else {
                5 + usize::from(packet[4])
            };
            inside = times.contains(&(pts(&packet[skip + 9..]) / 90 - start));
        }
        if inside {
            // A null packet's.
            packet[1] |= 0x1F;
            packet[2] = 0xFF;
        }
    }
    out
}

#[test]
fn whole_packets_that_a_transport_stream_lost_are_missed() {
    let file = file!("dubs.ts");
    // The third passage is from 8 to 10.1 s, and what is read for it ends before 12.
    for (times, damaged) in [
        (8700..9400, Some(true)),
        (9000..12_500, Some(true)),
        (9000..60_000, None),
    ] {
        let lost = without_packets(file, times.clone());
        assert_eq!(checked(&lost).audio[0].damaged, damaged, "{times:?}");
    }
    // Where the rate is over three times the mean, nothing is.
    let mut rich = Vec::new();
    for (i, packet) in file.as_chunks::<188>().0.iter().enumerate() {
        rich.extend_from_slice(packet);
        let share = i * 188 * 100 / file.len();
        if (40..60).contains(&share) {
            for _ in 0..9 {
                let mut null = [0xFF; 188];
                null[..4].copy_from_slice(&[0x47, 0x1F, 0xFF, 0x10]);
                rich.extend_from_slice(&null);
            }
        }
    }
    let r = checked(&rich);
    assert_eq!(r.audio[0].damaged, Some(false), "{:?}", r.not_told);
    // A frame that doesn't decode, and then nothing more.
    let mut lost = without_packets(file, 9500..60_000);
    let whole = without_packets(file, 8600..8800);
    let first = (0..file.len()).find(|&i| file[i] != whole[i]).unwrap() / 188 * 188;
    lost[first + 100..first + 180].fill(0xFF);
    assert_eq!(checked(&lost).audio[0].damaged, Some(true));
}

/// The time of a PES packet in its five bytes.
fn pts(time: &[u8]) -> u64 {
    u64::from(time[0] >> 1 & 7) << 30
        | u64::from(time[1]) << 22
        | u64::from(time[2] >> 1) << 15
        | u64::from(time[3]) << 7
        | u64::from(time[4] >> 1)
}

/// A transport stream whose times are `later` ticks later, on its 33-bit clock.
fn moved(file: &[u8], later: u64) -> Vec<u8> {
    let mut file = file.to_vec();
    for packet in file.as_chunks_mut::<188>().0 {
        let start = if packet[3] & 0x20 == 0 {
            4
        } else {
            5 + usize::from(packet[4])
        };
        let starts = packet[1] & 0x40 != 0;
        let Some(pes) = packet.get_mut(start..).filter(|p| starts && p.len() > 19) else {
            continue;
        };
        if pes[..3] != [0, 0, 1] {
            continue;
        }
        let count = match pes[7] >> 6 {
            2 => 1,
            3 => 2,
            _ => 0,
        };
        for time in pes[9..].as_chunks_mut::<5>().0.iter_mut().take(count) {
            let new = (pts(time) + later) % (1 << 33);
            time[0] = time[0] & 0xF1 | (new >> 29) as u8 & 0x0E;
            time[1] = (new >> 22) as u8;
            time[2] = (new >> 14) as u8 | 1;
            time[3] = (new >> 7) as u8;
            time[4] = (new << 1) as u8 | 1;
        }
    }
    file
}

#[test]
fn a_transport_streams_clock_may_go_back_to_0_anywhere() {
    let file = file!("dubs.ts");
    let clean = checked(file);
    let start = clean.file.as_ref().unwrap().start_ns.unwrap() as u64 * 9 / 100_000;
    for seconds in [0, 1, 3, 5, 9, 15] {
        let r = checked(&moved(file, (1 << 33) - start - seconds * 90_000));
        for (a, b) in r.audio.iter().zip(&clean.audio) {
            assert_eq!(a.damaged, b.damaged, "{seconds}");
            let times = |a: &AudioTrack| -> Vec<(u64, u64)> {
                let each = a.passages.iter();
                each.map(|p| (p.at_ms, p.length_ms)).collect()
            };
            for (x, y) in times(a).iter().zip(times(b)) {
                assert!(
                    x.0.abs_diff(y.0) <= 1 && x.1 == y.1,
                    "{seconds}: {x:?} {y:?}"
                );
            }
            assert_eq!(a.passages.len(), b.passages.len());
        }
        assert_eq!(pair(&r, 1, 2).same, Some(false));
    }
}
