use super::super::parse;
use super::*;

const MKV: &[u8] = include_bytes!("../../../../tests/files/sound-inside-64x48.mkv");
const MP4: &[u8] = include_bytes!("../../../../tests/files/sound-inside-64x48.mp4");

/// The stereo AAC of a cut of `data`, played: its left channel, from the cut's first frame.
fn play(data: &[u8], cuts: &[[&str; 2]]) -> Result<Vec<f32>, Error> {
    let (source, limits) = (data.to_vec(), Limits::default());
    let report = pieria_probe::probe(&source, &limits)?;
    let (mkv, mp4);
    let file = if data.starts_with(&[0x1A, 0x45]) {
        mkv = pieria_mkv::read(&source, &limits)?;
        File::Matroska(&mkv)
    } else {
        mp4 = pieria_mp4::read(&source, &limits)?;
        File::Mp4(&mp4)
    };
    let Ok((tracks, _)) = select(&report, 0, None, data == MKV, Some(false)) else {
        unreachable!()
    };
    let config = pieria_headers::aac::parse_audio_specific_config(&[0x11, 0x90])?;
    let mut decoder = pieria_aac::Decoder::from_config(&config)?;
    let mut out = Vec::new();
    for [from, to] in cuts {
        let args = ["0", "aac:1", from, to].map(OsString::from);
        let request = parse("segment-source".as_ref(), &args).unwrap();
        for frame in convert(&source, &file, &tracks, &report, 1, &request, &limits)? {
            assert_eq!(frame.pts, out.len() as i64, "the frames follow on");
            out.extend_from_slice(decoder.decode(&frame.data)?.channel(0).unwrap());
        }
    }
    Ok(out)
}

const CUTS: [[&str; 2]; 4] = [
    ["first", "1000000000"],
    ["1000000000", "2000000000"],
    ["2000000000", "3000000000"],
    ["3000000000", "end"],
];

fn loudest(played: &[f32], from_ms: usize, to_ms: usize) -> f32 {
    let part = &played[from_ms * 48..to_ms * 48];
    part.iter().fold(0.0, |most, x| most.max(x.abs()))
}

#[test]
fn a_picture_plays_on_in_silence_before_and_after_its_sound() {
    for data in [MP4, MKV] {
        let played = play(data, &CUTS).unwrap();
        // Four seconds, less the part of a last frame of 1,024 samples.
        assert!((3950 * 48..=4022 * 48).contains(&played.len()));
        assert!(loudest(&played, 0, 1170) < 1e-3);
        assert!(loudest(&played, 2330, 3950) < 1e-3);
        for from in (1210..2280).step_by(10) {
            assert!(loudest(&played, from, from + 10) > 0.05, "at {from} ms");
        }
    }
}

fn with_length(length: &str) -> Vec<u8> {
    let mut data = MKV.to_vec();
    let written = b"00:00:02.300000000";
    let at = data.windows(written.len()).position(|w| w == written);
    data[at.unwrap()..][..written.len()].copy_from_slice(length.as_bytes());
    data
}

#[test]
fn a_length_too_short_silences_no_sound() {
    let short = with_length("00:00:00.500000000");
    assert_eq!(play(&short, &CUTS).unwrap(), play(MKV, &CUTS).unwrap());
}

#[test]
fn sound_missing_before_the_end_the_file_gives_is_still_refused() {
    let long = with_length("00:00:04.000000000");
    assert!(play(&long, &CUTS[..2]).is_ok());
    assert!(play(&long, &CUTS[2..3]).is_err());
    assert!(play(&long, &CUTS[3..]).is_err());
}

#[test]
fn a_video_starting_late_in_mp4_ends_late_too() {
    let data = include_bytes!("../../../../../pieria-remux/tests/files/hevc-aac.mp4");
    let mut movie = pieria_mp4::read(data.as_slice(), &Limits::default()).unwrap();
    let id = u64::from(movie.tracks[0].id);
    let end = |movie: &_| video_end(&File::Mp4(movie), id, 2_000_000_000).unwrap();
    assert_eq!(end(&movie), 2_000_000_000);
    let half = pieria_mp4::Edit {
        duration: u64::from(movie.timescale) / 2,
        media_time: None,
        rate: 65536,
    };
    movie.tracks[0].edits.insert(0, half);
    assert_eq!(end(&movie), 2_500_000_000);
}
