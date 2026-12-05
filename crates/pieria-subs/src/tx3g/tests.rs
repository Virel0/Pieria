use super::*;

/// A sample description: justification, background, text box, default style, font table.
fn entry(justify: [u8; 2], background: [u8; 4], face: u8, size: u8, rgba: [u8; 4]) -> Vec<u8> {
    let mut data = vec![0, 0, 0, 0];
    data.extend(justify);
    data.extend(background);
    data.extend([0; 8]);
    data.extend([0, 0, 0, 0, 0, 1, face, size]);
    data.extend(rgba);
    let fonts = [&[0, 2, 0, 1, 5][..], b"Arial", &[0, 2, 4], b"Mono"].concat();
    data.extend((8 + fonts.len() as u32).to_be_bytes());
    data.extend(b"ftab");
    data.extend(fonts);
    data
}

/// A sample: its text, then a `styl` box with `runs` (start, end, font, face, size, rgba).
/// A style run: start, end, font, face, size, colour.
type Run = (u16, u16, u16, u8, u8, [u8; 4]);

fn sample(text: &str, runs: &[Run]) -> Vec<u8> {
    let mut data = (text.len() as u16).to_be_bytes().to_vec();
    data.extend(text.as_bytes());
    if !runs.is_empty() {
        data.extend((10 + 12 * runs.len() as u32).to_be_bytes());
        data.extend(b"styl");
        data.extend((runs.len() as u16).to_be_bytes());
        for &(start, end, font, face, size, rgba) in runs {
            data.extend(start.to_be_bytes());
            data.extend(end.to_be_bytes());
            data.extend(font.to_be_bytes());
            data.extend([face, size]);
            data.extend(rgba);
        }
    }
    data
}

fn read(entry: &[u8], samples: &[&[u8]]) -> Subtitles {
    let samples = (0..).zip(samples).map(|(i, data)| Sample {
        start_ns: i * 1_000_000_000,
        duration_ns: 500_000_000,
        data,
    });
    from_tx3g(entry, samples, &Limits::default()).unwrap()
}

#[test]
fn makes_the_default_style_from_the_description() {
    let plain = read(
        &entry([1, 0xFF], [0, 0, 0, 255], 0, 16, [255, 255, 255, 255]),
        &[],
    );
    let header = plain.script.unwrap().header;
    assert!(
        header.contains(&crate::ass_out::DEFAULT_HEADER[10].to_owned()),
        "{header:?}"
    );
    let styled = read(
        &entry(
            [0, 0],
            [0x10, 0x20, 0x30, 0x80],
            3,
            32,
            [0xFF, 0x80, 0x00, 0xC0],
        ),
        &[],
    );
    let header = styled.script.unwrap().header;
    assert!(
        header.contains(
            &"Style: Default,Arial,32,&H3f0080ff,&H3f0080ff,&H7f302010,&H7f302010,-1,-1,0,0,100,100,0,0,1,1,0,7,10,10,10,1"
                .to_owned()
        ),
        "{header:?}"
    );
}

#[test]
fn turns_style_runs_into_overrides() {
    let white = [255, 255, 255, 255];
    let entry = entry([1, 0xFF], [0, 0, 0, 255], 0, 16, white);
    let first = sample(
        "Hello there, bold\nnext",
        &[
            (6, 11, 1, 7, 32, [0xFF, 0, 0, 0x80]),
            (13, 17, 2, 1, 16, white),
        ],
    );
    let second = sample(
        "{x} \\N",
        &[(0, 3, 1, 0, 20, white), (3, 6, 1, 0, 0, white)],
    );
    let empty = sample("", &[]);
    let subtitles = read(&entry, &[&first, &empty, &second]);
    let texts: Vec<(i64, &str)> = subtitles
        .events
        .iter()
        .map(|e| (e.start_ns / 1_000_000_000, e.text.as_str()))
        .collect();
    assert_eq!(
        texts,
        vec![
            (
                0,
                "Hello {\\b1}{\\i1}{\\u1}{\\fs32}{\\1c&HFF&}{\\1a&H7F&}there{\\r}, {\\b1}{\\fnMono}bold{\\r}\\Nnext"
            ),
            (2, "{\\fs20}\\{{}x}{\\r}{\\fs0} \\\u{2060}N"),
        ]
    );
}

#[test]
fn reads_utf16_text_and_refuses_a_short_description() {
    let utf16: Vec<u8> = [0xFE, 0xFF]
        .into_iter()
        .chain("Hi ♫".encode_utf16().flat_map(u16::to_be_bytes))
        .collect();
    let mut data = (utf16.len() as u16).to_be_bytes().to_vec();
    data.extend(utf16);
    let entry = entry([1, 0xFF], [0, 0, 0, 255], 0, 16, [255; 4]);
    assert_eq!(read(&entry, &[&data]).events[0].text, "Hi ♫");
    assert!(
        read(&entry, &[b"\x00\x05ab"]).events.is_empty(),
        "cut short"
    );
    assert!(matches!(
        from_tx3g(&entry[..29], [], &Limits::default()),
        Err(Error::Truncated { .. })
    ));
}
