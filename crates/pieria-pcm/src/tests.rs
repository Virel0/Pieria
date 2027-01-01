use super::*;

/// A 16-bit stereo WAV file of `frames` frames, each sample its frame's number, negated on the
/// right (wrapping).
fn wav(frames: u32) -> Vec<u8> {
    let mut out =
        b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x02\0\x40\x1f\0\0\0\x7d\0\0\x04\0\x10\0data"
            .to_vec();
    out.extend((frames * 4).to_le_bytes());
    for i in 0..frames {
        let s = i as i16;
        out.extend(s.to_le_bytes());
        out.extend(s.wrapping_neg().to_le_bytes());
    }
    out
}

#[test]
fn blocks_follow_one_another_until_the_end_or_a_stop() {
    let bytes = wav(70_000);
    let file = read(&bytes, &Limits::default()).unwrap();
    let (mut lens, mut next) = (Vec::new(), 0);
    let frames = each_block(&bytes, &file, &Limits::default(), |block| {
        let Audio::Int(block) = block else { panic!() };
        let left = block.channel(0).unwrap();
        assert_eq!(left.first().copied(), Some(next as i16 as i32));
        assert_eq!(
            block.channel(1).unwrap().get(1).copied(),
            Some(i32::from(((next + 1) as i16).wrapping_neg()))
        );
        next += block.len;
        lens.push(block.len);
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    assert_eq!(frames, 70_000);
    assert_eq!(lens, [32_768, 32_768, 4_464]);
    let mut blocks = 0;
    let frames = each_block(&bytes, &file, &Limits::default(), |_| {
        blocks += 1;
        Ok(if blocks == 2 {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        })
    })
    .unwrap();
    assert_eq!((blocks, frames), (2, 65_536));
}

/// A source whose length isn't known, such as a live stream.
struct Unsized(Vec<u8>);

impl Source for Unsized {
    fn size(&self) -> Option<u64> {
        None
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<usize> {
        self.0.read_at(offset, buf)
    }
}

#[test]
fn a_file_cut_short() {
    let mut bytes = wav(100);
    bytes.truncate(bytes.len() - 6);
    let file = read(&bytes, &Limits::default()).unwrap();
    assert_eq!(file.frames, 98);
    // Where the length isn't known, the header is taken at its word and the end is an error.
    let source = Unsized(bytes);
    let file = read(&source, &Limits::default()).unwrap();
    assert_eq!(file.frames, 100);
    let result = each_block(&source, &file, &Limits::default(), |_| {
        Ok(ControlFlow::Continue(()))
    });
    assert!(matches!(result, Err(Error::Truncated { .. })));
}

#[test]
fn files_that_arent_pcm() {
    for start in [
        &b"RIFF\0\0\0\0AVI LIST"[..],
        b"FORM\0\0\0\08SVXVHDR",
        b"OggS\0\x02\0\0\0\0\0\0",
    ] {
        assert!(matches!(
            read(start, &Limits::default()),
            Err(Error::Unsupported { at: 0, .. })
        ));
    }
    assert!(matches!(
        read(&b"RIFF\0\0\0\0WAV"[..], &Limits::default()),
        Err(Error::Truncated { at: 11 })
    ));
}

#[test]
fn chunks_count_toward_the_element_limit() {
    let mut bytes = b"RIFF\0\0\0\0WAVE".to_vec();
    for _ in 0..10 {
        bytes.extend(b"JUNK\0\0\0\0");
    }
    let limits = Limits {
        max_elements: 5,
        ..Limits::default()
    };
    assert!(matches!(read(&bytes, &limits), Err(Error::TooLarge { .. })));
}

#[test]
fn chunks_are_listed_past_the_sound_up_to_damage() {
    let names = |bytes: &[u8]| -> Vec<[u8; 4]> {
        let found = chunks(bytes, &Limits::default()).unwrap();
        found.iter().map(|c| c.id).collect()
    };
    let mut bytes = wav(3);
    bytes.extend(b"note\x01\0\0\0n\0last\xFF\0\0\0cut short");
    assert_eq!(names(&bytes), [*b"fmt ", *b"data", *b"note", *b"last"]);
    let last = chunks(&bytes, &Limits::default()).unwrap()[3];
    assert_eq!((last.at, last.size), (bytes.len() as u64 - 9, 255));
    // What isn't a name ends the list, as a limit does.
    let at = bytes.len() - 27;
    assert_eq!(&bytes[at..at + 4], b"note");
    bytes[at] = 0;
    assert_eq!(names(&bytes), [*b"fmt ", *b"data"]);
    let limits = Limits {
        max_elements: 1,
        ..Limits::default()
    };
    assert_eq!(chunks(&bytes, &limits).unwrap().len(), 1);
    for other in [&b"RIFF\0\0\0\0AVI LIST\0\0\0\0"[..], b"FORM", b""] {
        assert!(names(other).is_empty());
    }
}
