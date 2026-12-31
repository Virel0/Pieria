//! Video and sound of ASF files: pictures at the times ffmpeg's decoder shows them, and what a run
//! from a later segment gives.

use std::path::{Path, PathBuf};

use super::lost_audio::frames;
use super::*;
use crate::cut::Cut;
use crate::gpu_decode::container::tests::{crc32, crcs};
use crate::testing::{crates, saved};

fn files() -> PathBuf {
    crates().join("pieria-cli/tests/files")
}

/// When ffmpeg's decoder shows each picture but the last few, in milliseconds, by file.
fn shown() -> Vec<(String, Vec<i64>)> {
    let all = std::fs::read_to_string(files().join("asf.times")).unwrap();
    all.lines()
        .map(|line| {
            let (name, times) = line.split_once(' ').unwrap();
            let times = times.split(' ').map(|t| t.parse().unwrap());
            (name.to_owned(), times.collect())
        })
        .collect()
}

#[test]
fn decodes_as_ffmpeg_does_at_the_times_it_gives() {
    let all = shown();
    assert_eq!(all.len(), 4);
    for (name, times) in all {
        let (got, _, ended) = decoded_on_the_processor(&files().join(format!("{name}.wmv")));
        let want = crcs(&files().join(format!("{name}.crc")));
        assert_eq!(ended, Ok(want.len() as u64), "{name}");
        let (at, pictures): (Vec<i64>, Vec<u32>) = got.into_iter().unzip();
        assert_eq!(pictures, want, "{name}");
        let times: Vec<i64> = times.iter().map(|ms| ms * 1_000_000).collect();
        assert_eq!(at[..times.len()], times, "{name}");
        // Those ffmpeg doesn't time follow at the stream's pace.
        assert!(
            at.windows(2)
                .all(|w| (39..85_000_000).contains(&(w[1] - w[0]))),
            "{name}"
        );
    }
}

#[test]
fn a_later_run_starts_at_a_keyframe() {
    for (name, _) in shown() {
        let path = files().join(format!("{name}.wmv"));
        let (full, ..) = decoded_on_the_processor(&path);
        for n in [0, full.len() / 2, full.len() - 1] {
            let (later, _, ended) = decoded_from(&path, Some(full[n].0));
            assert!(ended.is_ok(), "{name}, from picture {n}: {ended:?}");
            assert!(later.len() >= full.len() - n, "{name}, from picture {n}");
            assert!(full.ends_with(&later), "{name}, from picture {n}");
        }
    }
}

#[test]
fn a_later_run_gives_the_full_runs_sound() {
    let path = crates().join("pieria-asf/tests/files/mp3.wma");
    let starts = [0, 200_000_000, 400_000_000];
    for codec in ["aac", "flac", "alac"] {
        let full = frames(&path, codec, (&starts, 0));
        for from in 1..starts.len() {
            let later = frames(&path, codec, (&starts, from));
            assert!(!later.is_empty(), "{codec}, from {from}");
            assert!(full.ends_with(&later), "{codec}, from {from}");
        }
    }
}

#[test]
fn video_no_decoder_takes_is_refused_as_unsupported() {
    let asf = crates().join("pieria-asf/tests/files");
    let dir = std::env::temp_dir().join(format!("pieria-asf-refused-{}", std::process::id()));
    for name in ["wmv1-mp3-ac3.wmv", "wmv2-wmav2.wmv", "msmpeg4-wmav1.wmv"] {
        let args = "--video 0 --starts 0 --codec h264 --api cpu --encoder cpu";
        let args: Vec<OsString> = [asf.join(name).into(), dir.clone().into()]
            .into_iter()
            .chain(args.split(' ').map(OsString::from))
            .collect();
        let refused = transcode(&options::options(&args).unwrap()).unwrap_err();
        assert_eq!(refused.code, 4, "{name}: {}", refused.message);
        assert!(!dir.exists(), "{name}");
    }
}

#[test]
fn a_file_cut_short_gives_the_pictures_before_the_cut() {
    for (name, _) in shown() {
        let path = files().join(format!("{name}.wmv"));
        let whole = std::fs::read(&path).unwrap();
        let (full, ..) = decoded_on_the_processor(&path);
        let cut = saved(
            &format!("asf-cut-{name}.wmv"),
            &whole[..whole.len() * 3 / 5],
        );
        // Read as a job that writes segments does: one that fails at the cut gives the pictures its
        // threads happen to have done.
        let (mut got, met) = (Vec::new(), Cut::default());
        let mut out = |f: &pieria_gpu::decode::Frame<'_>, ns| got.push((ns, crc32(f.data)));
        let from = (Path::new(&*cut), None);
        let (_, ended) = decoded_to(Some(&met), Api::Cpu, from, None, &mut out);
        assert_eq!(ended, Ok(got.len() as u64), "{name}");
        assert_eq!(met.at(), Some(whole.len() as u64 * 3 / 5), "{name}");
        assert!(got.len() > 5 && got.len() < full.len(), "{name}");
        // The last pictures' times follow from frames the file no longer holds.
        let same = got.len() - 4;
        assert_eq!(got[..same], full[..same], "{name}");
    }
}
