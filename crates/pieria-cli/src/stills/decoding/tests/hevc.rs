//! H.265 decoded on the processor for stills: each picture and its time.

use super::*;
use crate::gpu_decode::container::tests::{crc32, crcs};
use crate::stills::reading::open_video;

/// Every picture shown of the CLI's test file `name` in the window from `from_ns` after its
/// start on, through `--api cpu`: its time after the start and its CRC-32.
fn pictures(name: &str, from_ns: i64, threads: usize) -> Vec<(i64, u32)> {
    let limits = Limits::default();
    let files = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    let opened = open_video(&files.join(name).into_os_string(), None, &limits).unwrap();
    let start = opened.start_ns;
    let plan = Plan::Window {
        from_ns: start + from_ns,
        until_ns: start + 10_000_000_000,
    };
    let want: Want = Rc::new(|_, _| true);
    let mut got = Vec::new();
    let mut each = |s: Shown<'_>| {
        let View::Gpu(f) = s.view else {
            panic!("{name}: not a decoder's frame")
        };
        got.push((s.pts_ns - start, crc32(f.data)));
        Ok(())
    };
    let api = (Api::Cpu, Some(Threads::new(threads)));
    let decoder = decode(&opened, plan, api, &limits, &want, &mut each).unwrap();
    assert_eq!(decoder, "cpu");
    got
}

#[test]
fn decodes_h265_on_the_processor_bit_for_bit_at_each_frames_time() {
    let files = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    for name in ["hevc-open-gop-176x144", "hevc-main10-176x144"] {
        let want = crcs(&files.join(format!("{name}.crc")));
        for kind in ["mkv", "mp4"] {
            let name = format!("{name}.{kind}");
            // The whole file, then from past its second keyframe, frame 8: decoding starts at
            // that CRA picture, whose three leading pictures are left out with their times.
            for (from_ns, first) in [(0, 0), (400_000_000, 8)] {
                for threads in [1, 3] {
                    let got = pictures(&name, from_ns, threads);
                    let frames: Vec<u32> = got.iter().map(|p| p.1).collect();
                    assert_eq!(frames, want[first..], "{name} from {from_ns}");
                    for (n, (t, _)) in (first as i64..).zip(&got) {
                        let at = n * 1_000_000_000 / 24;
                        assert!((t - at).abs() <= 1_000_000, "{name}: frame {n} at {t}");
                    }
                }
            }
        }
    }
}
