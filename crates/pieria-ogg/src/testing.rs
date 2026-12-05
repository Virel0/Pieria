//! Making Ogg pages for tests.

use crate::page::write_page;

/// Pages of one logical stream holding `packets`, at most `segments` lacing values a page, the
/// first page marked first and the last marked last; each page's granule position is the
/// number of packets ended so far, or none if none ended on it.
pub fn paginate(serial: u32, packets: &[&[u8]], segments: usize) -> Vec<Vec<u8>> {
    // Every packet's lacing values and bytes, in order, with where each packet ends.
    let mut laces: Vec<(u8, bool)> = Vec::new();
    for p in packets {
        let full = p.len() / 255;
        laces.extend(std::iter::repeat_n((255, false), full));
        laces.push(((p.len() % 255) as u8, true));
    }
    let bytes: Vec<u8> = packets.concat();
    let (mut pages, mut at, mut ended, mut continued) = (Vec::new(), 0, 0u64, false);
    let chunks: Vec<_> = laces.chunks(segments.max(1)).collect();
    for (i, chunk) in chunks.iter().enumerate() {
        let lacing: Vec<u8> = chunk.iter().map(|l| l.0).collect();
        let len: usize = lacing.iter().map(|&l| usize::from(l)).sum();
        let ends = chunk.iter().filter(|l| l.1).count() as u64;
        ended += ends;
        let flags = u8::from(continued)
            | if i == 0 { 2 } else { 0 }
            | if i + 1 == chunks.len() { 4 } else { 0 };
        let granule = (ends > 0).then_some(ended);
        pages.push(write_page(
            flags,
            granule,
            serial,
            i as u32,
            &lacing,
            &bytes[at..at + len],
        ));
        at += len;
        continued = chunk.last().is_some_and(|l| !l.1);
    }
    pages
}
