use pieria_headers::h264;
use pieria_ts::{Codec as TsCodec, Frame, StreamSetup, Writer};

use super::*;
use crate::File;

/// The sequence and picture parameter sets of the H.264 test file.
fn sets() -> [Vec<u8>; 2] {
    let file = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/files/from-ts-h264.ts"
    ))
    .unwrap();
    let ts = pieria_ts::read(file.as_slice(), &Limits::default()).unwrap();
    let mut out = [Vec::new(), Vec::new()];
    pieria_ts::each_payload(file.as_slice(), &ts, 0x100, &Limits::default(), |p| {
        for unit in nal::annex_b(&p.data) {
            match unit[0] & 0x1F {
                7 => out[0] = unit.to_vec(),
                8 => out[1] = unit.to_vec(),
                _ => {}
            }
        }
        Ok(ControlFlow::Break(()))
    })
    .unwrap();
    out
}

fn annex_b(units: &[&[u8]]) -> Vec<u8> {
    let starts = units.iter().map(|u| [&[0, 0, 0, 1], *u].concat());
    starts.collect::<Vec<_>>().concat()
}

const DELIMITER: &[u8] = &[9, 0xF0];

/// Picture `n`'s slice, an IDR one's if `key`.
fn slice(n: usize, key: bool) -> Vec<u8> {
    vec![if key { 0x65 } else { 0x41 }, 0x88, 0x55, 0x80 | n as u8]
}

/// A picture: when it's shown and decoded, and its access unit.
type Picture = (i64, i64, Vec<u8>);

/// 25 pictures a second for `seconds`, an IDR one each second with what `with` puts before its
/// slice.
fn pictures(seconds: usize, with: impl Fn(usize) -> Vec<Vec<u8>>) -> Vec<Picture> {
    let one = |n: usize| {
        let key = n.is_multiple_of(25);
        let before = if key { with(n / 25) } else { Vec::new() };
        let slice = slice(n, key);
        let units: Vec<&[u8]> = std::iter::once(DELIMITER)
            .chain(before.iter().map(Vec::as_slice))
            .chain([slice.as_slice()])
            .collect();
        let time = 90_000 + n as i64 * 3600;
        (time, time, annex_b(&units))
    };
    (0..seconds * 25).map(one).collect()
}

/// A transport stream of `pictures`, and AAC frames of 1,920 ticks from `heard` on up to its end.
fn stream_of(pictures: &[Picture], heard: std::ops::Range<i64>) -> Vec<u8> {
    let setup = |pid, codec| StreamSetup {
        pid,
        codec,
        language: None,
    };
    let codecs = [TsCodec::AnnexB { hevc: false }, TsCodec::Adts];
    let mut writer = Writer::new(&[
        setup(0x100, codecs[0].clone()),
        setup(0x101, codecs[1].clone()),
    ])
    .unwrap();
    let mut out = Vec::new();
    writer.start_chunk(&mut out);
    let mut audio = heard.start;
    for (pts, dts, data) in pictures {
        while audio < heard.end.min(*dts) {
            let mut frame = vec![0xFF, 0xF1, 0x4C, 0x80, 0x05, 0xFF, 0xFC];
            frame.resize(47, (audio / 1920) as u8);
            let frame = Frame {
                stream: 1,
                pts: audio,
                dts: audio,
                keyframe: true,
                data: &frame,
            };
            writer.write_frame(&frame, &mut out).unwrap();
            audio += 1920;
        }
        let frame = Frame {
            stream: 0,
            pts: *pts,
            dts: *dts,
            keyframe: false,
            data,
        };
        writer.write_frame(&frame, &mut out).unwrap();
    }
    writer.end_chunk(&mut out);
    out
}

/// What [`each_transport_packet`] gives of `file`, from the keyframe shown at `from` if given,
/// and how it ended.
fn read(file: &[u8], form: Form, from: Option<i64>) -> (Vec<Packet>, Result<(), Error>) {
    let limits = Limits::default();
    let ts = pieria_ts::read(file, &limits).unwrap();
    let report = pieria_probe::probe(file, &limits).unwrap();
    let [video, audio] = [0x100, 0x101].map(|id| report.streams.iter().find(|s| s.id == id));
    let audio = audio.filter(|a| crate::transport_time(&ts, a.id).is_some());
    let streams = Streams {
        video: video.unwrap(),
        audio,
        dolby_vision: false,
        dolby_vision_to_81: false,
    };
    let tracks = Tracks {
        video: 0x100,
        audio: audio.map(|a| a.id),
        reorder_frames: 0,
        frame_rate: (25, 1),
        audio_samples: None,
    };
    let start = from.map(|t| transport_copy_start(file, &ts, 0x100, t, &limits).unwrap());
    let mut out = Vec::new();
    let ended = each_transport_packet(
        file,
        &ts,
        (&tracks, &streams),
        (form, start),
        &limits,
        |p| {
            out.push(p);
            Ok(ControlFlow::Continue(()))
        },
    );
    (out, ended)
}

/// The writer adds 1.4 s to every time.
const DELAY: i64 = 126_000;

fn of(role: Role, packets: &[Packet]) -> Vec<Packet> {
    let of = packets.iter().filter(|p| p.role == role);
    of.cloned().collect()
}

fn refusal(ended: Result<(), Error>) -> &'static str {
    match ended {
        Err(Error::Unsupported { what, .. }) => what,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_keyframe_sent_without_its_sets_gets_the_ones_in_force() {
    let [sps, pps] = sets();
    let first = [sps.clone(), pps.clone()];
    let with = |second: usize| match second {
        0 => first.to_vec(),
        _ => Vec::new(),
    };
    let file = stream_of(&pictures(8, with), 90_000..810_000);
    let (all, ended) = read(&file, Form::Ts, None);
    ended.unwrap();
    let video = of(Role::Video, &all);
    assert_eq!(video.len(), 200);
    for (n, p) in video.iter().enumerate() {
        let slice = slice(n, n % 25 == 0);
        let want = match n % 25 {
            0 => annex_b(&[DELIMITER, &sps, &pps, &slice]),
            _ => annex_b(&[DELIMITER, &slice]),
        };
        assert!(p.data == want, "{n}");
        assert_eq!(p.keyframe, n % 25 == 0);
    }
    // From a later one, which is read from the first: the same pictures, and the same sound
    // from well before it.
    let at = video[125].pts;
    let (later, ended) = read(&file, Form::Ts, Some(at));
    ended.unwrap();
    assert!(of(Role::Video, &later) == video[125..]);
    let (sound, later) = (of(Role::Audio, &all), of(Role::Audio, &later));
    assert!(later[0].dts < at - 90_000);
    assert!(sound.ends_with(&later));
    // fMP4 has them in its setup, and the samples are the units stored.
    let (all, ended) = read(&file, Form::Fmp4, None);
    ended.unwrap();
    let units = nal::length_prefixed(&all[0].data, 4).unwrap();
    assert_eq!(units, [DELIMITER, &sps, &pps, &slice(0, true)]);
    let limits = Limits::default();
    let ts = pieria_ts::read(file.as_slice(), &limits).unwrap();
    let record = record(file.as_slice(), &ts, 0x100, &limits).unwrap();
    let read = pieria_headers::config::parse_avc_config(&record).unwrap();
    assert_eq!((read.sps, read.pps), (vec![sps], vec![pps]));
}

#[test]
fn sets_that_change_stay_in_band_and_are_refused_in_fmp4() {
    let [sps, pps] = sets();
    let mut other = pps.clone();
    *other.last_mut().unwrap() ^= 0x40;
    assert_eq!(
        h264::picture_ids(&pps).unwrap(),
        h264::picture_ids(&other).unwrap()
    );
    let with = |second: usize| match second {
        0 | 1 => vec![sps.clone(), pps.clone()],
        2 => vec![sps.clone(), other.clone()],
        _ => Vec::new(),
    };
    let file = stream_of(&pictures(4, with), 90_000..450_000);
    let (all, ended) = read(&file, Form::Ts, None);
    ended.unwrap();
    let video = of(Role::Video, &all);
    let last = annex_b(&[DELIMITER, &sps, &other, &slice(75, true)]);
    assert!(video[75].data == last);
    let (later, ended) = read(&file, Form::Ts, Some(video[75].pts));
    ended.unwrap();
    assert!(of(Role::Video, &later) == video[75..]);
    for from in [None, Some(video[50].pts), Some(video[75].pts)] {
        let (_, ended) = read(&file, Form::Fmp4, from);
        assert!(refusal(ended).starts_with("parameter sets that change"));
    }
}

#[test]
fn pictures_before_the_first_keyframe_are_left_out_and_their_sound_kept() {
    let [sps, pps] = sets();
    let mut all = pictures(3, |_| vec![sps.clone(), pps.clone()]);
    all.drain(..10);
    let (got, ended) = read(&stream_of(&all, 126_000..360_000), Form::Ts, None);
    ended.unwrap();
    let video = of(Role::Video, &got);
    assert_eq!((video.len(), video[0].keyframe), (50, true));
    assert_eq!(video[0].pts, 180_000 + DELAY);
    assert_eq!(of(Role::Audio, &got)[0].pts, 126_000 + DELAY);
}

#[test]
fn a_clock_that_falls_is_refused_as_its_met() {
    let [sps, pps] = sets();
    let mut all = pictures(6, |_| vec![sps.clone(), pps.clone()]);
    // The fourth second's times are the first's again, which halving the file may not see.
    for p in &mut all[75..100] {
        (p.0, p.1) = (p.0 - 270_000, p.1 - 270_000);
    }
    let (got, ended) = read(&stream_of(&all, 0..0), Form::Ts, None);
    assert_eq!(refusal(ended), JUMPS_BACK);
    assert_eq!(got.len(), 75);
}

#[test]
fn pictures_out_of_order_need_decoding_times() {
    let [sps, pps] = sets();
    let mut all = pictures(2, |_| vec![sps.clone(), pps.clone()]);
    // Shown in the order 0 2 1, and none says when it's decoded.
    (all[1].0, all[2].0) = (all[2].0, all[1].0);
    for p in &mut all {
        p.1 = p.0;
    }
    let (_, ended) = read(&stream_of(&all, 0..0), Form::Ts, None);
    assert!(refusal(ended).contains("when it's decoded"));
}

#[test]
fn a_packet_of_several_pictures_is_refused() {
    let [sps, pps] = sets();
    let mut all = pictures(2, |_| vec![sps.clone(), pps.clone()]);
    let next = all.remove(31).2;
    all[30].2.extend_from_slice(&next);
    let (got, ended) = read(&stream_of(&all, 0..0), Form::Ts, None);
    assert!(refusal(ended).contains("several pictures"));
    assert_eq!(got.len(), 30);
}

/// Bits as text, spaces left out, as bytes after a NAL unit's `header`.
fn unit(header: u8, bits: &str) -> Vec<u8> {
    let bits: Vec<u8> = bits.bytes().filter(|b| *b != b' ').collect();
    let mut out = vec![header];
    for byte in bits.chunks(8) {
        let value = byte.iter().fold(0, |n, b| n << 1 | (b - b'0'));
        out.push(value << (8 - byte.len()));
    }
    out
}

#[test]
fn two_fields_of_a_frame_are_one_picture() {
    // Main profile, level 3: sequence 0, frame numbers and order counts of 4 bits, a reference
    // frame, 4 by 2 map units of field macroblock pairs, no cropping or usability information.
    let sps = unit(
        0x67,
        "01001101 00000000 00011110 1 1 1 1 010 0 00100 010 0 1 1 0 0 1",
    );
    // Set 0 of both, CAVLC, a slice group, a reference each, no weights, QP 26, no extras.
    let pps = unit(0x68, "1 1 0 0 1 1 1 0 00 1 1 1 0 0 0 1");
    let limits = Limits::default();
    let mut sets = Sets::new(Coding::H264);
    assert_eq!(sets.take(&sps, &limits), Taken::New);
    assert_eq!(sets.take(&pps, &limits), Taken::New);
    assert!(sets.complete());
    // An I slice from the first macroblock, set 0, a frame number, a field and which, an order
    // count, no marking, QP as the set's.
    let field = |number: &str, bottom: &str| {
        unit(
            0x41,
            &format!("1 0001000 1 {number} 1 {bottom} 0000 0 1 1111 1"),
        )
    };
    let (top, bottom) = (field("0011", "0"), field("0011", "1"));
    assert!(sets.one_picture(&[DELIMITER, &top, &bottom], &limits));
    assert!(!sets.one_picture(&[&top, &top], &limits));
    assert!(!sets.one_picture(&[&top, &field("0100", "1")], &limits));
    assert!(!sets.one_picture(&[&top, &bottom, &top], &limits));
}

#[test]
fn a_start_that_isnt_a_keyframe_is_refused() {
    let [sps, pps] = sets();
    let file = stream_of(
        &pictures(6, |_| vec![sps.clone(), pps.clone()]),
        90_000..630_000,
    );
    let (got, ended) = read(&file, Form::Ts, Some(DELAY + 90_000 + 3 * 3600));
    assert!(matches!(ended, Err(Error::Invalid { .. })));
    assert!(got.iter().all(|p| p.role == Role::Audio));
}

#[test]
fn other_copies_still_refuse_its_audio() {
    let [sps, pps] = sets();
    let file = stream_of(
        &pictures(2, |_| vec![sps.clone(), pps.clone()]),
        90_000..270_000,
    );
    let limits = Limits::default();
    let ts = pieria_ts::read(file.as_slice(), &limits).unwrap();
    let report = pieria_probe::probe(file.as_slice(), &limits).unwrap();
    for mp4 in [false, true] {
        let stream = &report.streams[1];
        let copy = crate::AudioCopy::new(file.as_slice(), &File::Ts(&ts), stream, mp4, &limits);
        assert!(matches!(copy, Err(Error::Unsupported { .. })));
    }
}

#[test]
fn a_later_run_starts_where_every_set_came_whole() {
    let [sps, pps] = sets();
    // The fourth second's keyframe has one set of the two; the fifth's none.
    let with = |second: usize| match second {
        0 | 2 => vec![sps.clone(), pps.clone()],
        3 => vec![sps.clone()],
        _ => Vec::new(),
    };
    let file = stream_of(&pictures(6, with), 90_000..90_000);
    let same_from = |file: &[u8], second: usize| {
        let (all, ended) = read(file, Form::Ts, None);
        ended.unwrap();
        let (later, ended) = read(file, Form::Ts, Some(all[second * 25].pts));
        ended.unwrap();
        assert!(later == all[second * 25..], "from second {second}");
        assert!(nal::annex_b(&later[0].data).len() >= 4, "with its sets");
    };
    for second in 3..6 {
        same_from(&file, second);
    }
    // The third second's keyframe spread over two transport packets, the second one lost: its
    // sets may be cut short, so they come from the first's.
    let mut large = pictures(6, with);
    large[50].2.extend_from_slice(&[0x55; 400]);
    let mut file = stream_of(&large, 90_000..90_000);
    let limits = Limits::default();
    let ts = pieria_ts::read(file.as_slice(), &limits).unwrap();
    let time = 90_000 + 50 * 3600 + DELAY;
    let key = transport_copy_start(file.as_slice(), &ts, 0x100, time, &limits).unwrap();
    let lost = key.at as usize + 188;
    file.drain(lost..lost + 188);
    for second in 2..6 {
        same_from(&file, second);
    }
}

#[test]
fn sets_put_into_keyframes_stop_at_the_files_size() {
    let [sps, mut pps] = sets();
    // A picture parameter set of 60,000 bytes, sent once, and 200 small keyframes without.
    pps.extend_from_slice(&[0xFF; 60_000]);
    let with = |second: usize| match second {
        0 => vec![sps.clone(), pps.clone()],
        _ => Vec::new(),
    };
    let mut all = pictures(200, with);
    all.retain(|p| p.2.len() > 60_000 || (p.0 - 90_000) % 90_000 == 0);
    let file = stream_of(&all, 90_000..90_000);
    let (got, ended) = read(&file, Form::Ts, None);
    assert!(matches!(ended, Err(Error::Invalid { .. })), "{ended:?}");
    let copied: usize = got.iter().map(|p| p.data.len()).sum();
    assert!(copied <= 2 * file.len(), "{copied} from {}", file.len());
}

#[test]
fn a_copy_goes_on_past_bytes_lost_or_added() {
    let [sps, pps] = sets();
    let file = stream_of(
        &pictures(6, |_| vec![sps.clone(), pps.clone()]),
        90_000..90_000,
    );
    let (whole, ended) = read(&file, Form::Ts, None);
    ended.unwrap();
    // Just past the middle, within a packet.
    let (before, after) = file.split_at(file.len() / 2 / 188 * 188 + 50);
    for damaged in [
        [before, &[0xAA; 77], after].concat(),
        [before, &after[77..]].concat(),
    ] {
        let (got, ended) = read(&damaged, Form::Ts, None);
        ended.unwrap();
        assert!(got.len() >= whole.len() - 3, "{}", got.len());
        assert!(whole.ends_with(&got[got.len() - 60..]));
        // A later run is the whole one's end there too.
        let (later, ended) = read(&damaged, Form::Ts, Some(whole[125].pts));
        ended.unwrap();
        assert!(later.len() == 25 && got.ends_with(&later));
    }
}
