use std::ffi::OsString;
use std::path::{Path, PathBuf};

use pieria_core::Limits;
use pieria_headers::hdr::{ContentLight, HdrLight, Mastering, mp4_light};

use crate::transcode::{options, transcode};

/// Runs `flags` over the test file `input`, encoding H.265 on the processor.
fn run(name: &str, input: &str, flags: &str) -> PathBuf {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let input = here.join("tests/files").join(input);
    let folder = format!("pieria-light-{name}-{}", std::process::id());
    let out = std::env::temp_dir().join(folder);
    let flags = format!("--video 0 --api cpu --encoder cpu --qp 40 {flags}");
    let mut args = vec![input.into_os_string(), out.clone().into_os_string()];
    args.extend(flags.split_whitespace().map(OsString::from));
    transcode(&options::options(&args).unwrap()).unwrap();
    out
}

/// The light the boxes of the first track's sample entry in the file at `path` give.
fn mp4(path: &Path) -> HdrLight {
    let data = std::fs::read(path).unwrap();
    let movie = pieria_mp4::read(&data, &Limits::default()).unwrap();
    let mut light = HdrLight::default();
    for atom in &movie.tracks[0].entries[0].extra {
        let own = mp4_light(atom.kind.bytes(), &atom.data);
        light.mastering = light.mastering.or(own.mastering);
        light.content = light.content.or(own.content);
    }
    std::fs::remove_file(path).unwrap();
    light
}

/// A P3 display with a D65 white, lit from `min` to 1,000 cd/m2, and its content's light.
fn light(min: u64, max_cll: u16, max_fall: u16) -> HdrLight {
    HdrLight {
        mastering: Some(Mastering {
            primaries: [[13_250, 34_500], [7_500, 3_000], [34_000, 16_000]],
            white: [15_635, 16_450],
            max_luminance: 10_000_000,
            min_luminance: min,
        }),
        content: Some(ContentLight { max_cll, max_fall }),
        ..HdrLight::default()
    }
}

/// HDR10 that the stream alone gives the light of, and the container alone.
const IN_STREAM: &str = "hevc-pq-128x96.mkv";
const IN_CONTAINER: &str = "../../../pieria-mkv/tests/files/hevc-mastering.mkv";

#[test]
fn an_mp4_file_and_fragments_give_the_light_of_hdr10() {
    for (input, expected) in [
        (IN_STREAM, light(50, 600, 200)),
        (IN_CONTAINER, light(1, 1_000, 400)),
    ] {
        let file = run("mp4", input, "--codec h265 --format mp4");
        assert_eq!(mp4(&file), expected, "{input}");
        let dir = run("fmp4", input, "--codec h265 --format fmp4 --starts 0");
        assert_eq!(mp4(&dir.join("init.mp4")), expected, "{input}");
        std::fs::remove_dir_all(dir).unwrap();
        // Tone-mapped, nothing is left of it.
        let sdr = "--codec h265 --format mp4 --tonemap sdr";
        assert_eq!(mp4(&run("sdr", input, sdr)), HdrLight::default());
    }
}

#[test]
fn a_matroska_file_gives_the_light_of_hdr10() {
    for (input, [min, cll, fall]) in [
        (IN_STREAM, [0.005, 600.0, 200.0]),
        (IN_CONTAINER, [0.0001, 1_000.0, 400.0]),
    ] {
        let path = run("mkv", input, "--codec h265 --format mkv");
        let file = std::fs::File::open(&path).unwrap();
        let mkv = pieria_mkv::read(&file, &Limits::default()).unwrap();
        let colour = mkv.tracks[0].video.as_ref().unwrap().colour.unwrap();
        let near = |v: Option<f64>, to: f64| assert!((v.unwrap() - to).abs() < 1e-9, "{v:?} {to}");
        let m = colour.mastering.unwrap();
        near(m.red_x, 0.68);
        near(m.red_y, 0.32);
        near(m.green_x, 0.265);
        near(m.green_y, 0.69);
        near(m.blue_x, 0.15);
        near(m.blue_y, 0.06);
        near(m.white_x, 0.3127);
        near(m.white_y, 0.329);
        near(m.luminance_max, 1_000.0);
        near(m.luminance_min, min);
        assert_eq!(colour.max_cll.map(|v| v as f64), Some(cll), "{input}");
        assert_eq!(colour.max_fall.map(|v| v as f64), Some(fall), "{input}");
        std::fs::remove_file(path).unwrap();
    }
}
