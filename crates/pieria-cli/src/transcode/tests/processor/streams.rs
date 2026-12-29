//! Pictures the processor makes by what their stream says of them: its light, and a bit depth that
//! changes midway.

use super::*;
use crate::gpu_decode::container::tests::{frames, with_video};
use crate::testing::Saved;

#[test]
fn hdr_is_tone_mapped_on_the_processor_by_the_light_the_stream_says() {
    use pieria_scale::Transfer::{Hlg, Pq};
    let hdr = |transfer, range, target, output| pieria_scale::Settings {
        depth: 10,
        colour: pieria_scale::Colour::ToneMap {
            transfer,
            range,
            target,
        },
        ..scaling([128, 96], output)
    };
    // Its MaxCLL is 600 cd/m2, and its mastering display's black 0.005.
    let pq = |peak| hdr(Pq, [0.005, peak], 203.0, [96, 72]);
    let hlg = |target| hdr(Hlg, [0.0, 1000.0], target, [128, 96]);
    for (input, extra, settings, other) in [
        (
            "hevc-pq-128x96.mkv",
            "--height 72 --tonemap sdr",
            pq(600.0),
            pq(1000.0),
        ),
        (
            "hevc-hlg-128x96.mkv",
            "--tonemap 100",
            hlg(100.0),
            hlg(120.0),
        ),
    ] {
        let own = errors(input, extra, &settings);
        // Every picture is nearer to its own light than to another.
        let others = errors(input, extra, &other);
        for (n, (own, other)) in own.iter().zip(&others).enumerate() {
            // The first picture can't take the bits to come as close as the rest.
            let most = if n == 0 { 5.0 } else { 2.0 };
            assert!(own < other && *own < most, "{input}, {n}: {own}, {other}");
        }
    }
}

/// The H.265 files `names`, whose sequences have the same numbers, joined into one: the second's
/// parameter sets come before its first frame.
fn joined(names: [&str; 2]) -> Saved {
    let [(private, mut stored), (_, second)] = names.map(|name| frames(&file(name)));
    let stream = std::fs::read(file(&names[1].replace(".mkv", ".h265"))).unwrap();
    let mut sets = Vec::new();
    let units = pieria_headers::nal::annex_b(&stream);
    for unit in units
        .iter()
        .filter(|u| matches!(u[0] >> 1, 32..=34))
        .take(3)
    {
        sets.extend((unit.len() as u32).to_be_bytes());
        sets.extend_from_slice(unit);
    }
    for (n, (time, data, key)) in second.into_iter().enumerate() {
        let own = if n == 0 { &sets[..] } else { &[] };
        stored.push((time + 10_000, [own, &data].concat(), key));
    }
    let stored = stored.into_iter().map(|(time, data, _)| (time, data));
    with_video("V_MPEGH/ISO/HEVC", private, stored.collect())
}

#[test]
fn a_bit_depth_that_changes_midway_goes_on_where_pictures_are_processed() {
    let (ten, eight) = ("hevc-main10-176x144.mkv", "hevc-open-gop-176x144.mkv");
    for (names, depths) in [([ten, eight], [10, 8]), ([eight, ten], [8, 10])] {
        let input = joined(names);
        let into = |out: &str, extra: &str| {
            let out = std::env::temp_dir().join(format!("{out}-{}.mp4", std::process::id()));
            let _ = std::fs::remove_file(&out);
            let flags = "--video 0 --codec h264 --api cpu --encoder cpu --format mp4 --qp 4";
            let mut args = vec![input.clone(), out.clone().into_os_string()];
            args.extend(
                flags
                    .split(' ')
                    .chain(extra.split_whitespace())
                    .map(OsString::from),
            );
            (transcode(&options::options(&args).unwrap()), out)
        };
        let (done, out) = into("pieria-depths", "--height 72");
        done.unwrap();
        let made = pictures(&out);
        let mut at = 0;
        for (name, depth) in names.into_iter().zip(depths) {
            let settings = pieria_scale::Settings {
                depth,
                ..scaling([176, 144], [88, 72])
            };
            let mut scaler = pieria_scale::Scaler::new(&settings, &Limits::default()).unwrap();
            for (_, source) in pictures(Path::new(&file(name))) {
                let mut scaled = Vec::new();
                scaler.picture(&source, &mut scaled).unwrap();
                let error = error(&made[at].1, &scaled);
                assert!(error < 2.0, "{names:?}, {at}: {error}");
                at += 1;
            }
        }
        assert_eq!(made.len(), at);
        let _ = std::fs::remove_file(out);
    }
}

#[test]
fn an_h264_stream_says_its_colours_itself() {
    // A transport stream has nowhere else for them.
    for (input, extra, codes, full) in [
        ("vp9-bt709-full-colr-256x144.mp4", "", [1, 1, 1], true),
        ("hevc-hlg-128x96.mkv", "", [9, 18, 9], false),
        ("hevc-hlg-128x96.mkv", " --tonemap sdr", [1, 1, 1], false),
    ] {
        let extra = format!("--starts 0 --format ts --qp 30{extra}");
        let (dir, done) = run(
            &format!("says{}{full}{}", codes[1], input.len()),
            input,
            &extra,
        );
        done.unwrap();
        let first = &segment(&dir, 0)[0];
        let set = first.units.iter().find(|u| u[0] & 0x1F == 7).unwrap();
        let colour = pieria_headers::h264::parse_sps(set)
            .unwrap()
            .colour
            .unwrap();
        let said = [colour.primaries, colour.transfer, colour.matrix];
        assert_eq!((said, colour.full_range), (codes, full), "{input}{extra}");
        let _ = std::fs::remove_dir_all(dir);
    }
}
