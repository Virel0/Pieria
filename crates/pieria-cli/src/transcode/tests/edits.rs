//! One file of an MP4 whose edit list keeps a part of its media, as a cut without encoding leaves
//! it: the rest isn't shown.

use super::super::gpu_tests::file;
use super::*;
use crate::testing::saved;

/// The test file with a picture every 512 ticks of 12,288 a second, the first shown at 1,024, and
/// sound from tick 3,776 of 48,000 on.
const FILE: &str = "av-late-audio-176x144.mp4";

/// The file with its video's edit starting `start` pictures in and lasting `pictures`, and its
/// sound's lasting `frames` of 1,024 samples.
fn edited(start: u32, pictures: u32, frames: u32) -> Vec<u8> {
    let mut data = std::fs::read(file(FILE)).unwrap();
    let mut lists = data.windows(4).enumerate();
    let mut at = || lists.find(|(_, w)| w == b"elst").unwrap().0;
    // Past the atom's name, version and flags, and count; the sound's first edit is empty.
    let (video, sound) = (at() + 12, at() + 12 + 12);
    let mut put = |at: usize, value: u32| data[at..at + 4].copy_from_slice(&value.to_be_bytes());
    put(video, pictures * 2_000);
    put(video + 4, 1_024 + start * 512);
    put(sound, frames * 1_024);
    data
}

/// The frames of each track of what `transcode` makes of `input`, its sound given `codec`, and
/// when each track starts, in its own ticks.
fn frames(input: &[u8], codec: &str) -> Vec<(usize, i64)> {
    let source = saved(&format!("edited-{codec}.mp4"), input);
    let out = format!("pieria-edits-{codec}-{}.mp4", std::process::id());
    let out = std::env::temp_dir().join(out);
    let _ = std::fs::remove_file(&out);
    let flags = "--video 0 --audio 1 --codec h264 --format mp4 --qp 40 --api cpu --encoder cpu";
    let mut args = vec![source.clone(), out.clone().into_os_string()];
    args.extend(flags.split(' ').map(OsString::from));
    args.extend(["--audio-codec", codec].map(OsString::from));
    transcode(&options::options(&args).unwrap()).unwrap();
    let data = std::fs::read(&out).unwrap();
    let _ = std::fs::remove_file(out);
    let movie = pieria_mp4::read(&data, &Limits::default()).unwrap();
    let of = |track: &pieria_mp4::Track| {
        let samples = track.sample_tables.times.iter().map(|t| t.count as usize);
        let empty = setup::empty_edits_ns(&track.edits, movie.timescale);
        (samples.sum(), empty / 1_000_000)
    };
    movie.tracks.iter().map(of).collect()
}

#[test]
fn what_an_edit_list_leaves_out_isnt_shown() {
    // As ffmpeg keeps them: pictures and frames from the edit's start until its end.
    for (start, pictures, sound) in [(0, 24, 43), (5, 19, 43), (0, 10, 12), (7, 10, 12)] {
        let input = edited(start, pictures, sound);
        for codec in ["copy", "aac"] {
            let [video, audio] = frames(&input, codec)[..] else {
                panic!("two tracks");
            };
            let which = format!("{start}, {pictures}, {codec}");
            assert_eq!(video, (pictures as usize, 0), "{which}");
            // Encoded again, a frame of priming and one for the rest are more.
            let most = sound as usize + if codec == "aac" { 2 } else { 0 };
            assert!(
                (sound as usize..=most).contains(&audio.0),
                "{which}: {audio:?}"
            );
            // 78.67 ms.
            assert!((78..=79).contains(&audio.1), "{which}: {audio:?}");
        }
    }
}
