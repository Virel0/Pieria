use std::cell::Cell;

use super::*;

/// A chunk, its size as `big` says, with a pad byte after odd contents.
fn chunk(id: &[u8; 4], big: bool, contents: &[u8]) -> Vec<u8> {
    let size = contents.len() as u32;
    let size = if big {
        size.to_be_bytes()
    } else {
        size.to_le_bytes()
    };
    let pad = &[0][..contents.len() % 2];
    [&id[..], &size, contents, pad].concat()
}

fn riff(id: &[u8; 4], contents: &[u8]) -> Vec<u8> {
    chunk(id, false, contents)
}

/// A WAV file of `chunks`.
fn wav(chunks: &[Vec<u8>]) -> Vec<u8> {
    let body = chunks.concat();
    let size = (body.len() as u32 + 4).to_le_bytes();
    [b"RIFF", &size[..], b"WAVE", &body].concat()
}

/// An AIFF file of `chunks`, each a name and contents.
fn aiff(chunks: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
    let body: Vec<u8> = chunks
        .iter()
        .flat_map(|(id, contents)| chunk(id, true, contents))
        .collect();
    let size = (body.len() as u32 + 4).to_be_bytes();
    [b"FORM", &size[..], b"AIFF", &body].concat()
}

/// An `INFO` list of `texts`.
fn list(texts: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
    let texts = texts.iter().flat_map(|(id, text)| riff(id, text));
    riff(b"LIST", &[b"INFO".to_vec(), texts.collect()].concat())
}

/// An ID3v2.4 tag of text frames.
fn id3_tag(frames: &[(&[u8; 4], &str)]) -> Vec<u8> {
    let frames = frames.iter().flat_map(|(id, text)| {
        let size = [0, 0, 0, text.len() as u8 + 1];
        [&id[..], &size, &[0, 0, 3], text.as_bytes()].concat()
    });
    let frames: Vec<u8> = frames.collect();
    let size = [0, 0, (frames.len() >> 7) as u8, frames.len() as u8 & 0x7F];
    [&b"ID3\x04\x00\x00"[..], &size, &frames].concat()
}

fn read(file: &[u8]) -> Tags {
    crate::tags::read(file, &Limits::default()).unwrap()
}

fn pairs(expected: &[(&str, &str)]) -> Tags {
    expected
        .iter()
        .map(|&(name, value)| (name.to_owned(), value.to_owned()))
        .collect()
}

fn data() -> Vec<u8> {
    riff(b"data", &[7; 9])
}

#[test]
fn info_texts_are_named_as_ffmpeg_names_them() {
    let texts = list(&[
        (b"INAM", b"Name\0"),
        (b"iart", b"  Artist\0rest"),
        (b"IPRD", b"Album"),
        (b"IPRT", b"1"),
        (b"ITRK", b"3/12\0"),
        (b"ICRD", b"2024-05-01\0"),
        (b"IGNR", b""),
        (b"IKEY", b"Caf\xE9\0"),
        (b"ISFT", b"An encoder\0"),
        (b"I\xE9\x01c", b"no name"),
    ]);
    let expected = pairs(&[
        ("title", "Name"),
        ("artist", "  Artist"),
        ("album", "Album"),
        ("track", "3/12"),
        ("date", "2024-05-01"),
        ("genre", ""),
        ("IKEY", "Café"),
    ]);
    // Before the sound, and after sound of an odd length.
    assert_eq!(read(&wav(&[texts.clone(), data()])), expected);
    assert_eq!(read(&wav(&[data(), texts])), expected);
}

#[test]
fn info_texts_may_lack_the_pad_byte() {
    let texts = [
        &b"INFOINAM\x03\0\0\0abcIART\x01\0\0\0d "[..],
        b"IKEY\x01\0\0\0e",
    ]
    .concat();
    let expected = pairs(&[("title", "abc"), ("artist", "d"), ("IKEY", "e")]);
    assert_eq!(read(&wav(&[riff(b"LIST", &texts)])), expected);
}

#[test]
fn a_wrong_size_ends_the_reading_quietly() {
    let good = riff(b"INAM", b"good");
    let long = [&b"IART"[..], &500u32.to_le_bytes(), b"cut"].concat();
    let texts = [b"INFO".to_vec(), good.clone(), long].concat();
    let file = wav(&[data(), riff(b"LIST", &texts)]);
    assert_eq!(read(&file), pairs(&[("title", "good")]));
    // A list longer than the file gives what the file has of it.
    let size = 5000u32.to_le_bytes();
    let whole = wav(&[data(), [b"LIST", &size[..], b"INFO", &good].concat()]);
    assert_eq!(read(&whole), pairs(&[("title", "good")]));
    // An ID3v2 tag has its own length.
    let mut tag = riff(b"id3 ", &id3_tag(&[(b"TIT2", "t"), (b"TPE1", "a")]));
    tag[4] = 12;
    assert_eq!(
        read(&wav(&[tag])),
        pairs(&[("title", "t"), ("artist", "a")])
    );
}

#[test]
fn sound_without_a_size_runs_to_the_end() {
    let texts = list(&[(b"INAM", b"in the sound")]);
    for size in [0, u32::MAX] {
        let sound = [b"data", &size.to_le_bytes()[..]].concat();
        assert!(read(&wav(&[sound, texts.clone()])).is_empty());
    }
    // A `ds64` chunk gives it, in an RF64 file.
    let mut sizes = [0u8; 28];
    sizes[8] = 9;
    let mut sound = data();
    sound[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
    let mut file = wav(&[riff(b"ds64", &sizes), sound, texts]);
    assert!(read(&file).is_empty());
    file[..4].copy_from_slice(b"RF64");
    assert_eq!(read(&file), pairs(&[("title", "in the sound")]));
}

#[test]
fn id3_counts_before_info_and_info_before_the_broadcast_extension() {
    let mut bext = vec![0u8; 602];
    bext[..4].copy_from_slice(b"Desc");
    bext[256..260].copy_from_slice(b"Orig");
    bext[288..291].copy_from_slice(b"Ref");
    bext[320..338].copy_from_slice(b"2024-05-0110:11:12");
    bext[338] = 5;
    bext[346] = 1;
    bext[348..380].fill(0xAB);
    bext.extend(b"A=PCM\r\n");
    let id3 = riff(b"id3 ", &id3_tag(&[(b"TIT2", "ID3"), (b"TCON", "")]));
    let info = list(&[
        (b"INAM", b"INFO"),
        (b"ICMT", b""),
        (b"ICRD", b"1999"),
        (b"IGNR", b"Genre"),
    ]);
    let bext = riff(b"bext", &bext);
    let umid = format!("0x{}", "AB".repeat(32));
    let mut expected = pairs(&[
        ("comment", "Desc"),
        ("encoded_by", "Orig"),
        ("originator_reference", "Ref"),
        ("date", "1999"),
        ("creation_time", "10:11:12"),
        ("time_reference", "5"),
        ("umid", &umid),
        ("coding_history", "A=PCM\r\n"),
        ("title", "ID3"),
        ("genre", "Genre"),
    ]);
    expected.sort();
    for order in [
        [&bext, &info, &id3],
        [&id3, &info, &bext],
        [&info, &id3, &bext],
    ] {
        let mut tags = read(&wav(&order.map(Clone::clone)));
        tags.sort();
        assert_eq!(tags, expected);
    }
}

#[test]
fn a_short_broadcast_extension_gives_what_it_holds() {
    let mut bext = vec![0u8; 340];
    bext[0] = b'D';
    assert_eq!(
        read(&wav(&[riff(b"bext", &bext)])),
        pairs(&[("comment", "D")])
    );
    // No UMID before version 1.
    bext.resize(602, 9);
    bext[256..338].fill(0);
    bext[346] = 0;
    bext[347] = 0;
    let tags = read(&wav(&[riff(b"bext", &bext)]));
    assert!(tags.iter().all(|(name, _)| name != "umid"), "{tags:?}");
}

#[test]
fn aiffs_text_chunks_are_tags() {
    let id3 = id3_tag(&[(b"TIT2", "ID3"), (b"TRCK", "3/12")]);
    let file = aiff(&[
        (b"NAME", b"Odd"),
        (b"AUTH", b"Author\0"),
        (b"ANNO", b"One"),
        (b"SSND", &[0; 11]),
        (b"(c) ", b"2024"),
        (b"ANNO", b"Two"),
    ]);
    let expected = pairs(&[
        ("title", "Odd"),
        ("author", "Author"),
        ("copyright", "2024"),
        ("comment", "Two"),
    ]);
    assert_eq!(read(&file), expected);
    for id in [b"ID3 ", b"id3 "] {
        let file = aiff(&[(id, &id3), (b"SSND", &[0; 9]), (b"NAME", b"Text")]);
        assert_eq!(read(&file), pairs(&[("title", "ID3"), ("track", "3/12")]));
    }
}

/// A file of `size` bytes, `start` and then zeros up to `end`, that counts what is read of it.
struct Counted {
    start: Vec<u8>,
    end: Vec<u8>,
    size: u64,
    read: Cell<u64>,
}

impl Source for Counted {
    fn read_at(&self, at: u64, buf: &mut [u8]) -> std::io::Result<usize> {
        let end = self.size - self.end.len() as u64;
        let mut got = 0;
        for (at, out) in (at..self.size).zip(buf) {
            *out = match usize::try_from(at).ok().and_then(|i| self.start.get(i)) {
                Some(&b) => b,
                None if at >= end => self.end[(at - end) as usize],
                None => 0,
            };
            got += 1;
        }
        self.read.set(self.read.get() + got as u64);
        Ok(got)
    }

    fn size(&self) -> Option<u64> {
        Some(self.size)
    }
}

#[test]
fn the_sound_of_a_large_file_isnt_read() {
    let sound = 3_000_000_000u32;
    let texts = list(&[(b"INAM", b"after")]);
    let start = [&b"RIFF\0\0\0\0WAVEdata"[..], &sound.to_le_bytes()].concat();
    let file = Counted {
        size: start.len() as u64 + u64::from(sound) + texts.len() as u64,
        start,
        end: texts,
        read: Cell::new(0),
    };
    let tags = crate::tags::read(&file, &Limits::default()).unwrap();
    assert_eq!(tags, pairs(&[("title", "after")]));
    assert!(file.read.get() < 200, "{} bytes read", file.read.get());
}

#[test]
fn many_chunks_and_large_ones_stay_within_limits() {
    // Tags that each claim the rest of the file: together they may take what one may.
    let tag = [&b"id3 \x0A\0\0\0"[..], b"ID3\x04\0\0\x00\x1E\x7F\x7F"].concat();
    let file = Counted {
        start: wav(&vec![tag; 1000]),
        end: Vec::new(),
        size: 4 << 20,
        read: Cell::new(0),
    };
    let limits = Limits {
        max_allocation: 1 << 20,
        ..Limits::default()
    };
    assert!(crate::tags::read(&file, &limits).unwrap().is_empty());
    assert!(
        file.read.get() > 1_000_000,
        "{} bytes read",
        file.read.get()
    );
    assert!(
        file.read.get() < 1_100_000,
        "{} bytes read",
        file.read.get()
    );
    // A list over the limits is left unread, and the next is read.
    let long = list(&[(b"IART", &[b'x'; 2000])]);
    let limits = Limits {
        max_allocation: 1000,
        ..Limits::default()
    };
    let file = wav(&[long, list(&[(b"INAM", b"short")])]);
    let tags = crate::tags::read(file.as_slice(), &limits).unwrap();
    assert_eq!(tags, pairs(&[("title", "short")]));
}

#[test]
fn a_text_too_large_to_read_gives_no_empty_tag() {
    let limits = Limits {
        max_allocation: 100,
        ..Limits::default()
    };
    let file = aiff(&[(b"NAME", &[b'x'; 200]), (b"AUTH", b"Author")]);
    let tags = crate::tags::read(&file[..], &limits).unwrap();
    assert_eq!(tags, pairs(&[("author", "Author")]));
}
