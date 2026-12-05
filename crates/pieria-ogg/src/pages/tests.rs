use super::*;
use crate::page::write_page;

fn all(data: &[u8], from: u64) -> (Vec<(u64, u32)>, u64) {
    let mut reader = PageReader::new(data, from);
    let mut seen = Vec::new();
    while let Some((at, page)) = reader.next_page().unwrap() {
        seen.push((at, page.sequence));
    }
    (seen, reader.skipped())
}

#[test]
fn reads_pages_in_order() {
    let mut data = write_page(2, Some(0), 1, 0, &[3], b"abc");
    data.extend(write_page(4, Some(1), 1, 1, &[1], b"d"));
    let (seen, skipped) = all(&data, 0);
    assert_eq!(seen, [(0, 0), (31, 1)]);
    assert_eq!(skipped, 0);
}

#[test]
fn steps_over_junk_and_damaged_pages() {
    let mut data = b"junk OggS more junk".to_vec();
    let first = data.len() as u64;
    data.extend(write_page(2, Some(0), 1, 0, &[3], b"abc"));
    let mut damaged = write_page(0, Some(1), 1, 1, &[3], b"xyz");
    damaged[30] ^= 1;
    data.extend(&damaged);
    let third = data.len() as u64;
    data.extend(write_page(4, Some(2), 1, 2, &[1], b"d"));
    let (seen, skipped) = all(&data, 0);
    assert_eq!(seen, [(first, 0), (third, 2)]);
    assert_eq!(skipped, first + damaged.len() as u64);
}

#[test]
fn a_page_cut_short_by_the_end_is_not_read() {
    let mut data = write_page(2, Some(0), 1, 0, &[3], b"abc");
    let page = write_page(4, Some(1), 1, 1, &[5], b"defgh");
    data.extend(&page[..page.len() - 1]);
    assert_eq!(all(&data, 0).0, [(0, 0)]);
}

#[test]
fn finds_a_capture_pattern_across_its_search_chunks() {
    for pad in [
        SEARCH - 6,
        SEARCH - 3,
        SEARCH - 2,
        SEARCH - 1,
        SEARCH,
        3 * SEARCH + 1,
    ] {
        let mut data = vec![0x55; pad];
        data.extend(write_page(2, Some(0), 1, 0, &[3], b"abc"));
        assert_eq!(all(&data, 0).0, [(pad as u64, 0)], "{pad}");
    }
}

#[test]
fn stops_where_its_told() {
    let mut data = write_page(2, Some(0), 1, 0, &[3], b"abc");
    let end = data.len() as u64;
    data.extend(write_page(4, Some(1), 1, 1, &[1], b"d"));
    let mut reader = PageReader::new(&data[..], 0);
    reader.stop_at(end + 10);
    assert!(reader.next_page().unwrap().is_some());
    assert!(reader.next_page().unwrap().is_none());
}
