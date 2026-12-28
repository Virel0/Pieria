//! AV1 decoded on the processor for stills: each picture and its time.

use std::ops::ControlFlow;

use super::*;
use crate::gpu_decode::container::tests::{crc32, crcs, frames};
use crate::stills::reading::open_video;
use crate::testing::{saved, video_matroska};

/// Every picture shown of the file `name` in the window from `from_ns` after its start on,
/// through `--api cpu`: its time after the start and its CRC-32.
fn pictures(name: &std::ffi::OsString, from_ns: i64, threads: usize) -> Vec<(i64, u32)> {
    let limits = Limits::default();
    let opened = open_video(name, None, &limits).unwrap();
    let start = opened.start_ns;
    let plan = Plan::Window {
        from_ns: start + from_ns,
        until_ns: start + 10_000_000_000,
    };
    let want: Want = Rc::new(|_, _| true);
    let mut got = Vec::new();
    let mut each = |s: Shown<'_>| {
        let View::Gpu(f) = s.view else {
            panic!("not a decoder's frame")
        };
        got.push((s.pts_ns - start, crc32(f.data)));
        Ok(())
    };
    let api = (Api::Cpu, Some(Threads::new(threads)));
    let decoder = decode(&opened, plan, api, &limits, &want, &mut each).unwrap();
    assert_eq!(decoder, "cpu");
    got
}

fn files() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/files")
}

#[test]
fn decodes_av1_on_the_processor_bit_for_bit_at_each_frames_time() {
    let access = "../../../pieria-gpu/tests/files/av1-access-256x144.crc";
    for (name, crc, rate) in [
        ("av1-access-256x144", access, 25),
        ("av1-grain10-176x144", "av1-grain10-176x144.crc", 24),
    ] {
        let want = crcs(&files().join(crc));
        for kind in ["webm", "mp4"] {
            let name = files().join(format!("{name}.{kind}")).into_os_string();
            // The whole file, then from past its second key frame, frame 8.
            for (from_ns, first) in [(0, 0), (400_000_000, 8)] {
                for threads in [1, 3] {
                    let got = pictures(&name, from_ns, threads);
                    let frames: Vec<u32> = got.iter().map(|p| p.1).collect();
                    assert_eq!(frames, want[first..], "{name:?} from {from_ns}");
                    for (n, (t, _)) in (first as i64..).zip(&got) {
                        let at = n * 1_000_000_000 / rate;
                        assert!((t - at).abs() <= 1_000_000, "{name:?}: frame {n} at {t}");
                    }
                }
            }
        }
    }
}

#[test]
fn a_dropped_av1_unit_takes_its_own_time_with_it_on_any_threads() {
    // The fourth frame's unit is cut short, so it is dropped while the threads still have the
    // frames before it: each other picture keeps its own time.
    let name = files().join("av1-access-256x144.webm").into_os_string();
    let (private, stored) = frames(&name);
    let times: Vec<i64> = stored.iter().map(|f| f.0).collect();
    let dropped = 3;
    let broken = (0..)
        .zip(stored)
        .map(|(n, (at, mut data, key))| {
            if n == dropped {
                data.truncate(data.len() / 2);
            }
            (at, key, data)
        })
        .collect();
    let mkv = video_matroska(("V_AV1", &private), [256, 144], broken);
    let mkv = saved("dropped-av1.mkv", &mkv);
    let mut want = times.clone();
    want.remove(dropped);
    for threads in [1, 3, 6] {
        let got = pictures(&mkv, 0, threads);
        let got: Vec<i64> = got.iter().map(|p| p.0 / 1_000_000).collect();
        assert_eq!(got, want, "{threads} threads");
    }
}

/// Every picture of an AV1 file on the processor, or those `wanted`, by their places, with the
/// frames that were left out.
fn picked(name: &str, wanted: Option<&[usize]>) -> (Vec<(i64, u32)>, usize) {
    let limits = Limits::default();
    let opened = open_video(&files().join(name).into_os_string(), None, &limits).unwrap();
    let mut times = Vec::new();
    let (skipping, mut left_out) = (Skipping::new(&limits), 0);
    opened
        .each_frame(None, &limits, &mut |f| {
            times.push(f.pts_ns.unwrap());
            left_out += usize::from(skipping.may_leave_out(&opened, &f.data));
            Ok(ControlFlow::Continue(()))
        })
        .unwrap();
    let wanted: Option<Vec<i64>> = wanted.map(|w| w.iter().map(|&n| times[n]).collect());
    let opened = open_video(&files().join(name).into_os_string(), None, &limits).unwrap();
    let plan = Plan::Window {
        from_ns: opened.start_ns,
        until_ns: opened.start_ns + 60_000_000_000,
    };
    let want: Want = Rc::new(move |t, _| wanted.as_ref().is_none_or(|w| w.contains(&t)));
    let mut shown = Vec::new();
    let mut each = |s: Shown<'_>| {
        let View::Gpu(f) = s.view else {
            panic!("not a frame of samples")
        };
        shown.push((s.pts_ns, crc32(f.data)));
        Ok(())
    };
    let api = (Api::Cpu, Some(Threads::new(2)));
    decode(&opened, plan, api, &limits, &want, &mut each).unwrap();
    (shown, left_out)
}

#[test]
fn leaves_out_frames_nothing_is_decoded_from_with_the_same_pictures() {
    let mut any = 0;
    for name in ["av1-access-256x144.webm", "av1-grain10-176x144.mp4"] {
        let (full, left_out) = picked(name, None);
        any += left_out;
        for wanted in [[1, 5], [2, 7], [0, full.len() - 1]] {
            let (some, _) = picked(name, Some(&wanted));
            for n in wanted {
                assert!(some.contains(&full[n]), "{name}: picture {n} of {wanted:?}");
            }
            assert!(some.iter().all(|p| full.contains(p)), "{name}: {wanted:?}");
            assert!(
                some.len() <= full.len() - left_out + 2,
                "{name}: {wanted:?}"
            );
        }
    }
    assert!(any > 0, "no frame was one to leave out");
}
