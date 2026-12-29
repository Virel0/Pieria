use super::*;

#[test]
fn an_id3_tag_ends_after_its_size_and_any_footer() {
    assert_eq!(after_id3(b"ID3\x04\0\0\0\0\x01\x02MAC "), 10 + 128 + 2);
    assert_eq!(after_id3(b"ID3\x04\0\x10\0\0\x01\x02MAC "), 20 + 128 + 2);
    assert_eq!(after_id3(b"MAC \x96\x0f\0\0\0\0"), 0);
}

#[test]
fn frame_starts_run_on_past_4_gib() {
    let mut data = vec![0u8; 5];
    for start in [100u32, 0xFFFF_FF00, 16, 32] {
        data.extend(start.to_le_bytes());
    }
    let starts = seek_table(data.as_slice(), 5, 5, 4, &Limits::default()).unwrap();
    let four = 1u64 << 32;
    assert_eq!(starts, [105, 0xFFFF_FF05, four + 21, four + 37]);
    // A table longer than the file isn't read.
    let long = seek_table(data.as_slice(), 5, 5, u32::MAX, &Limits::default());
    assert_eq!(long, Err(Error::Truncated { at: 5 }));
}

#[test]
fn a_frame_is_read_from_the_word_it_starts_in() {
    let info = Info {
        version: 3990,
        level: crate::Level::Fast,
        sample_rate: 44_100,
        channels: 1,
        bits_per_sample: 16,
        float: false,
        frame_samples: 1000,
        last_frame_samples: 10,
        frames: 2,
        mask: 0,
    };
    let file = File {
        info,
        starts: vec![101, 1007],
        end: None,
        size: Some(1100),
    };
    let limits = Limits::default();
    let span = |from, skip, len, samples| Span {
        from,
        skip,
        len,
        samples,
    };
    assert_eq!(file.frame(0, &limits), Some(Ok(span(101, 0, 908, 1000))));
    assert_eq!(file.frame(1, &limits), Some(Ok(span(1005, 2, 96, 10))));
    assert_eq!(file.frame(2, &limits), None);
    // Tags after the last frame aren't read past what ten samples could take.
    let tagged = File {
        size: Some(1 << 30),
        ..file
    };
    assert_eq!(tagged.frame(1, &limits), Some(Ok(span(1005, 2, 4128, 10))));
}
