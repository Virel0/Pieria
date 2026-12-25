use std::sync::mpsc;

use super::*;
use crate::transcode::audio::Message;

fn video(dts: i64) -> Packet {
    Packet {
        role: Role::Video,
        pts: dts,
        dts,
        duration: None,
        keyframe: dts == 0,
        data: Vec::new(),
    }
}

#[test]
fn video_after_the_sounds_end_isnt_held() {
    let (send, receive) = mpsc::sync_channel(4);
    let track = TrackSetup {
        id: 2,
        timescale: 1000,
        language: None,
        entry: pieria_fmp4::SampleEntry::Audio {
            sample_rate: 1000,
            channels: 1,
            sample_size: 16,
            codec: pieria_fmp4::AudioCodec::Alac { config: Vec::new() },
        },
        extra: Vec::new(),
    };
    let mut converted = Converted {
        queue: Queue::new(receive),
        track,
        last: None,
        ended: false,
    };
    let frame = AudioFrame {
        samples: 0,
        placed: 0,
        lasts: 40,
        data: Vec::new(),
    };
    send.send(Message::Frame(frame)).unwrap();
    send.send(Message::End(Ok(()))).unwrap();
    let clock = Clock { timescale: 1000 };
    let mut segmenter = Segmenter::new(vec![0], 0, (clock, Some(clock)));
    // The sound ends at 40 ms; every picture is placed as it comes.
    for n in 0..50 {
        let mut placed = segmenter.push(video(n * 40));
        placed.extend(
            converted
                .feed(&mut segmenter, Some((n * 40, clock)))
                .unwrap(),
        );
        let pictures = placed.iter().filter(|p| p.1.role == Role::Video).count();
        assert_eq!(pictures, 1, "picture {n}");
    }
}
