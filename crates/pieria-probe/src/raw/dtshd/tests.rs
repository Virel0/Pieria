use super::*;
use crate::{AudioProfile, Details, probe, speakers::*};

fn chunk(id: &[u8; 8], data: &[u8]) -> Vec<u8> {
    let mut bytes = id.to_vec();
    bytes.extend((data.len() as u64).to_be_bytes());
    bytes.extend(data);
    bytes
}

fn wrapper(xch: bool) -> Vec<u8> {
    // A 512-sample, 1,024-byte, 48 kHz 3/2 DTS core with an LFE and
    // ES mastering. Only an XCH extension adds another speaker.
    let mut frame = vec![
        0x7f, 0xfe, 0x80, 0x01, 0xfc, 0x3c, 0x3f, 0xf2, 0x75, 0xe0, 0x0d, 0x38, 0x40, 0x00,
    ];
    if xch {
        frame[10] |= 0x10;
    }
    frame.resize(1024, 0);
    let mut file = chunk(b"DTSHDHDR", &[0; 16]);
    file.extend(chunk(b"SKIPTHIS", b"STRMDATA"));
    let mut timing = vec![0, 0, 1, 0, 0xbb, 0x80, 0, 0, 0, 3, 2, 0];
    timing.resize(24, 0);
    file.extend(chunk(b"AUPR-HDR", &timing));
    file.extend(chunk(b"STRMDATA", &frame.repeat(3)));
    file
}

#[test]
fn first_presentation_duration_and_discrete_surround() {
    for xch in [false, true] {
        let r = probe(&wrapper(xch), &Limits::default()).unwrap();
        assert_eq!(r.container, Container::Dts);
        assert_eq!(r.duration_ns, Some(32_000_000));
        let h = r.dts_hd_header.unwrap();
        assert_eq!(
            (h.frames, h.samples_per_frame, h.sample_rate),
            (3, 512, 48_000)
        );
        let Details::Audio(a) = &r.streams[0].details else {
            panic!()
        };
        let bed = L | R | C | LS | RS | LFE1;
        if xch {
            assert_eq!(
                (a.profile, a.channels, a.speakers),
                (Some(AudioProfile::DtsEs), Some(7), Some(bed | CS))
            );
        } else {
            assert_eq!(
                (a.profile, a.channels, a.speakers),
                (Some(AudioProfile::Dts), Some(6), Some(bed))
            );
        }
    }
}

#[test]
fn rejects_missing_short_or_overflowing_chunks_and_respects_limits() {
    let data = wrapper(false);
    let limits = Limits::default();
    for n in [4, 8, 16, 50, 60, 78, 104, data.len() - 1] {
        assert!(probe(&data[..n], &limits).is_err());
    }
    let mut bad = data.clone();
    bad[8..16].fill(0xff);
    assert!(probe(&bad, &limits).is_err());
    let mut bad = data.clone();
    bad[56..64].fill(0);
    assert!(probe(&bad, &limits).is_err());
    let mut bad = data.clone();
    bad[75..78].fill(0);
    assert!(probe(&bad, &limits).is_err());
    let small = Limits {
        max_allocation: 1023,
        ..limits
    };
    assert!(matches!(probe(&data, &small), Err(Error::TooLarge { .. })));
    let few = Limits {
        max_elements: 3,
        ..limits
    };
    assert!(matches!(probe(&data, &few), Err(Error::TooLarge { .. })));
}

#[test]
fn a_trim_past_the_stream_leaves_the_file_described() {
    // 1,024 priming samples and 1,500 to keep, of the 1,536 coded: ffprobe describes such a file
    // as any other, so only a decoder that must keep to the counts can refuse it.
    let mut file = wrapper(false);
    let payload = file.windows(8).position(|w| w == b"AUPR-HDR").unwrap() + 16;
    file[payload + 12..payload + 17].copy_from_slice(&[0, 0, 0, 5, 0xDC]);
    file[payload + 19..payload + 21].copy_from_slice(&[4, 0]);
    let r = probe(&file, &Limits::default()).unwrap();
    assert_eq!(r.duration_ns, Some(32_000_000));
    let stream = dts_hd_stream(&file, &Limits::default()).unwrap();
    assert_eq!((stream.skip, stream.keep), (1024, Some(1500)));
}
