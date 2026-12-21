//! Reads any bytes as a music file's tags, whole and as each kind of file the reader tells
//! apart (a FLAC file, an ID3v2 tag, an Ogg file, an MP4 file), and their chapters: nothing
//! panics, every tag that comes back has a name, and no chapter ends before it starts.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;

fuzz_target!(|data: &[u8]| {
    let limits = Limits {
        max_allocation: 1 << 22,
        max_elements: 1 << 14,
        ..Limits::default()
    };
    let starts: [&[u8]; 5] = [
        b"",
        b"fLaC",
        b"ID3\x03\x00\x00",
        b"OggS",
        b"\x00\x00\x00\x10ftyp",
    ];
    for start in starts {
        let file = [start, data].concat();
        if let Ok(tags) = pieria_probe::tags::read(file.as_slice(), &limits) {
            assert!(tags.iter().all(|(name, _)| !name.is_empty()));
        }
        if let Ok(chapters) = pieria_probe::tags::chapters(file.as_slice(), &limits, Some(1 << 40))
        {
            assert!(
                chapters
                    .iter()
                    .all(|c| c.end_ns.is_none_or(|end| end >= c.start_ns))
            );
        }
    }
});
