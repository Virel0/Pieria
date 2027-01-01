//! What each command is given, from its arguments.

use super::*;

fn given(line: &str) -> Access {
    let args: Vec<OsString> = line.split(' ').map(OsString::from).collect();
    of(&args)
}

/// What a command that uses threads is given, beside what tells how many.
fn threaded(line: &str) -> Access {
    let mut access = given(line);
    let own = access.read.len().checked_sub(PROCESSORS.len()).unwrap();
    assert_eq!(access.read[own..], PROCESSORS.map(PathBuf::from), "{line}");
    access.read.truncate(own);
    access
}

fn inputs(names: &[&str]) -> Access {
    Access {
        inputs: names.iter().map(OsString::from).collect(),
        ..Access::default()
    }
}

fn paths(names: &[&str]) -> Vec<PathBuf> {
    names.iter().map(PathBuf::from).collect()
}

#[test]
fn commands_that_describe_a_file_are_given_it_alone() {
    for line in [
        "probe in",
        "identify in",
        "identify --full in",
        "identify in --full",
        "keyframes in",
        "keyframes in 1",
        "packets in 0 --intervals 1%2",
        "check in",
        "check --max-ms 5 in",
    ] {
        let expected = Access {
            once: true,
            ..inputs(&["in"])
        };
        assert_eq!(given(line), expected, "{line}");
    }
    for line in ["fonts in", "subtitles in 2 --to ass"] {
        assert_eq!(given(line), inputs(&["in"]), "{line}");
    }
    for line in [
        "loudness in 1",
        "loudness --threads 2 in",
        "silence --noise -30dB in",
        "pcm in --format s16le",
    ] {
        assert_eq!(threaded(line), inputs(&["in"]), "{line}");
    }
    assert_eq!(threaded("loudness --album a b"), inputs(&["a", "b"]));
    let compared = "--width 2 --height 2 --format nv12 a b";
    assert_eq!(threaded(&format!("ssim {compared}")), inputs(&["a", "b"]));
    assert_eq!(
        threaded("nmr --channels 2 --rate 48000 a b"),
        inputs(&["a", "b"])
    );
}

#[test]
fn audio_check_opens_its_file_itself() {
    // Opened beforehand, a pipe would hold it up.
    let access = threaded("audio-check --start-ms 5 in 1");
    assert_eq!(access.read, paths(&["in"]));
    assert!(access.inputs.is_empty());
}

#[test]
fn a_wavpack_file_brings_its_correction_file() {
    assert_eq!(threaded("loudness a.wv").read, paths(&["a.wvc"]));
    assert_eq!(
        threaded("convert a.wv out --to flac").read,
        paths(&["a.wvc"])
    );
}

#[test]
fn a_conversion_is_given_its_output() {
    for format in ["alac", "flac", "eac3", "ac3", "mp3", "aac", "opus"] {
        let line = format!("convert --threads 1 in out --to {format}");
        let expected = inputs(&["in"]).writing(Output::File("out".into()));
        assert_eq!(threaded(&line), expected, "{line}");
    }
    let level = threaded("level in out --gain 1 --true-peak -1");
    assert_eq!(level.output, Output::File("out".into()));
    assert_eq!(threaded("decode in -o out").output, level.output);
}

#[test]
fn folders_are_given_as_the_command_makes_them_or_not() {
    let output = |line| given(line).output;
    assert_eq!(output("fonts in dir"), Output::Folder("dir".into()));
    let pictures = "subtitles in --pictures dir";
    assert_eq!(output(pictures), Output::Folder("dir".into()));
    let made = Output::MadeFolder("dir".into());
    assert_eq!(output("remux in dir --video 0 --starts 0"), made);
    let hls = "transcode in dir --video 0 --starts 0 --codec h264";
    assert_eq!(output(hls), made);
    let hosted = "transcode-source --video 0 --starts 0 --codec h264";
    assert_eq!(output(hosted), Output::PrivateFolder("hls".into()));
}

#[test]
fn a_file_put_in_place_once_whole_is_given_by_its_other_names() {
    let output = |line| threaded(line).output;
    let copy = "remux in out --format mkv";
    assert_eq!(output(copy), Output::Copy("out".into()));
    let renamed = |parts: &[&str]| Output::Renamed("out".into(), paths(parts));
    assert_eq!(
        output("transcode in out --video 0 --format mp4 --codec h264"),
        renamed(&["out.samples.part"])
    );
    assert_eq!(
        output("transcode in out --video 0 --format mkv --codec h264"),
        renamed(&["out.pictures.part", "out.part"])
    );
}

#[test]
fn only_what_may_use_a_gpu_is_given_the_drivers() {
    let transcode = "transcode in dir --video 0 --starts 0";
    let cpu = "--api cpu --encoder cpu";
    for line in [
        "gpu".to_owned(),
        "gpu-encode in out --width 2 --height 2 --fps 25/1 --codec h264".to_owned(),
        "nvenc-encode in out --width 2 --height 2 --fps 25/1 --codec h264".to_owned(),
        "gpu-decode in -o out".to_owned(),
        "trickplay in dir --width 320".to_owned(),
        "black-frames in".to_owned(),
        format!("{transcode} --codec h264"),
        format!("{transcode} --codec h264 --encoder cpu"),
        // A GPU maps tones where there is one.
        format!("{transcode} --codec h264 {cpu} --tonemap sdr"),
        // The source may have 10 bits, whose colours the processor doesn't change.
        format!("{transcode} --codec h265 {cpu} --matrix bt709"),
    ] {
        assert!(given(&line).gpu, "{line}");
    }
    for line in [
        "probe in".to_owned(),
        "gpu-decode in -o out --api cpu".to_owned(),
        "trickplay in dir --width 320 --api cpu".to_owned(),
        "black-frames in --api cpu".to_owned(),
        format!("{transcode} --codec h264 {cpu}"),
        format!("{transcode} --codec h264 {cpu} --height 480 --matrix bt709"),
        format!("{transcode} --codec h265 {cpu} --matrix bt709 --depth 8"),
        format!("{transcode} --codec av1 {cpu} --format fmp4"),
    ] {
        let access = given(&line);
        assert!(!access.gpu, "{line}");
        assert_eq!(access.inputs, ["in"], "{line}");
    }
}

#[test]
fn burning_in_subtitles_takes_them_and_the_fonts() {
    let line = "gpu-decode in -o out --subtitles subs --fonts dir";
    let access = threaded(line);
    assert_eq!(access.inputs, ["in", "subs"]);
    let mut fonts = paths(&["dir"]);
    fonts.extend(pieria_ass::system_folders());
    assert_eq!(access.read, fonts);
}

#[test]
fn what_isnt_understood_is_given_nothing() {
    for line in [
        "lock",
        "--version",
        "a-command-nobody-added a b",
        "convert in out",
        "gpu-decode in",
        "transcode in out",
        "remux in",
        // A host's bytes come through pipes.
        "probe-source",
        "segment-source 0 1 first end",
    ] {
        assert_eq!(given(line), Access::default(), "{line}");
    }
    assert_eq!(of(&[]), Access::default());
}
