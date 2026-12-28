use super::*;

/// An ADTS frame of AAC LC at 48 kHz with `channels`, its `len` bytes of data all `fill`.
fn adts(channels: u8, len: usize, fill: u8) -> Vec<u8> {
    let whole = len + 7;
    let mut out = vec![
        0xFF,
        0xF1,
        1 << 6 | 3 << 2 | channels >> 2,
        (channels & 3) << 6 | (whole >> 11) as u8,
        (whole >> 3) as u8,
        (whole as u8 & 7) << 5 | 0x1F,
        0xFC,
    ];
    out.resize(whole, fill);
    out
}

/// An E-AC-3 frame of six blocks at 48 kHz, substream `substream` of type `kind`.
fn eac3(kind: u8, substream: u8, len: usize) -> Vec<u8> {
    let words = len / 2 - 1;
    let mut out = vec![
        0x0B,
        0x77,
        kind << 6 | substream << 3 | (words >> 8) as u8,
        words as u8,
        // 48 kHz, six blocks, two channels; the stream's identification, 16.
        0x34,
        0x80,
    ];
    out.resize(len, 0);
    out
}

/// Cuts `packets`, each data and its stated time, and gives the frames and how it ended.
fn cut(kind: Kind, packets: &[(&[u8], Option<u64>)]) -> (Vec<Cut>, Result<(), Error>) {
    let mut cutter = Cutter::new(kind, 48_000);
    let mut out = Vec::new();
    let mut run = || -> Result<(), Error> {
        for (n, (data, pts)) in packets.iter().enumerate() {
            cutter.push(data, *pts, &Limits::default())?;
            while let Some(cut) = cutter.next(false, |t| t as i64)? {
                out.push(cut);
            }
            if n + 1 == packets.len() {
                while let Some(cut) = cutter.next(true, |t| t as i64)? {
                    out.push(cut);
                }
            }
        }
        Ok(())
    };
    let ended = run();
    (out, ended)
}

fn times(cuts: &[Cut]) -> Vec<i64> {
    cuts.iter().map(|c| c.time).collect()
}

#[test]
fn a_packets_time_is_its_first_frames_and_the_rest_count_on() {
    let frames: Vec<Vec<u8>> = (0..6).map(|n| adts(2, 50 + n, n as u8)).collect();
    let all = frames.concat();
    // The first packet ends in the third frame, the second in the fifth.
    let (a, rest) = all.split_at(130);
    let (b, c) = rest.split_at(130);
    // The second states a time of its own for the fourth frame.
    let packets = [(a, Some(9000)), (b, Some(15_000)), (c, None)];
    let (cuts, ended) = cut(Kind::Adts, &packets);
    ended.unwrap();
    assert_eq!(times(&cuts), [9000, 10_920, 12_840, 15_000, 16_920, 18_840]);
    assert!(cuts.iter().map(|c| &c.data).eq(&frames));
}

#[test]
fn frames_before_the_first_time_and_the_end_of_one_cut_are_left_out() {
    let frames: Vec<Vec<u8>> = (0..5).map(|n| adts(2, 50, n)).collect();
    let all = frames.concat();
    // From within the first frame, to within the last.
    let packets = [
        (&all[20..100], None),
        (&all[100..180], Some(500)),
        (&all[180..270], None),
    ];
    let (cuts, ended) = cut(Kind::Adts, &packets);
    ended.unwrap();
    assert_eq!(times(&cuts), [500, 2420]);
    assert!(cuts[0].data == frames[2] && cuts[1].data == frames[3]);
}

#[test]
fn a_frame_that_lost_bytes_is_left_out_and_the_next_found() {
    let frames: Vec<Vec<u8>> = (0..6).map(|n| adts(2, 200, n)).collect();
    let mut all = frames.concat();
    // Half the third frame.
    all.drain(207 * 2 + 100..207 * 3);
    let (cuts, ended) = cut(Kind::Adts, &[(&all, Some(0))]);
    ended.unwrap();
    let kept: Vec<&Vec<u8>> = cuts.iter().map(|c| &c.data).collect();
    assert_eq!(
        kept,
        [&frames[0], &frames[1], &frames[3], &frames[4], &frames[5]]
    );
}

#[test]
fn a_whole_frame_before_damage_is_kept() {
    let frames: Vec<Vec<u8>> = (0..5).map(|n| adts(2, 200, n)).collect();
    let mut all = frames.concat();
    // The third frame's header and what follows.
    all[207 * 2..207 * 2 + 60].fill(0xAA);
    let (cuts, ended) = cut(Kind::Adts, &[(&all, Some(0))]);
    ended.unwrap();
    let kept: Vec<&Vec<u8>> = cuts.iter().map(|c| &c.data).collect();
    assert_eq!(kept, [&frames[0], &frames[1], &frames[3], &frames[4]]);
}

#[test]
fn a_clock_set_back_a_little_drops_the_overlap_and_further_is_refused() {
    let two = [adts(2, 50, 1), adts(2, 50, 2)].concat();
    let near = [
        (&two[..], Some(200_000)),
        (&two, Some(200_500)),
        (&two, Some(204_000)),
    ];
    let (cuts, ended) = cut(Kind::Adts, &near);
    ended.unwrap();
    // Of the second packet's frames, the first is shown before the last one, the other after.
    assert_eq!(times(&cuts), [200_000, 201_920, 202_420, 204_000, 205_920]);
    let far = [(&two[..], Some(200_000)), (&two, Some(1000))];
    let (_, ended) = cut(Kind::Adts, &far);
    assert!(matches!(ended, Err(Error::Unsupported { what, .. }) if what == JUMPS_BACK));
}

#[test]
fn eac3_substreams_go_with_the_frame_before() {
    let frame = [eac3(0, 0, 100), eac3(1, 0, 60)].concat();
    let all = [eac3(1, 0, 60), frame.clone(), frame.clone(), frame.clone()].concat();
    let (cuts, ended) = cut(Kind::Ac3, &[(&all, None), (&frame, Some(5))]);
    ended.unwrap();
    assert_eq!(cuts.len(), 1, "one has a time");
    let (cuts, ended) = cut(Kind::Ac3, &[(&all[60..], Some(0)), (&frame, None)]);
    ended.unwrap();
    assert_eq!(times(&cuts), [0, 2880, 5760, 8640]);
    assert!(cuts.iter().all(|c| c.data == frame));
}

#[test]
fn an_fmp4_sample_is_raw_aac_of_one_kind() {
    let all = [adts(2, 50, 1), adts(1, 50, 2)].concat();
    let (cuts, ended) = cut(Kind::Adts, &[(&all, Some(0))]);
    ended.unwrap();
    let [first, second] = &cuts[..] else {
        panic!("two frames");
    };
    // AAC LC, 48 kHz, two channels.
    assert_eq!(first.aac_config().unwrap(), [0x11, 0x90]);
    let head = first.head;
    assert_eq!(first.clone().sample(Kind::Adts, &head).unwrap(), [1; 50]);
    let changed = second.clone().sample(Kind::Adts, &head);
    assert!(matches!(changed, Err(Error::Unsupported { .. })));
}

#[test]
fn any_bytes_are_gone_over_once_and_never_held() {
    // Sync words everywhere, each a frame's by its header alone.
    let noise: Vec<u8> = (0..200_000u32)
        .map(|n| {
            if n % 9 < 2 {
                0xFF
            } else {
                ((n * 7919) >> 5) as u8
            }
        })
        .collect();
    for kind in [Kind::Adts, Kind::Loas, Kind::Ac3, Kind::Mpeg] {
        let mut cutter = Cutter::new(kind, 48_000);
        for packet in noise.chunks(1000) {
            cutter.push(packet, Some(0), &Limits::default()).unwrap();
            while cutter.next(false, |t| t as i64).unwrap().is_some() {}
            // Two frames of the longest kind and a packet.
            assert!(cutter.data.len() < 2 * 8200 + 1000, "{kind:?}");
        }
    }
}
