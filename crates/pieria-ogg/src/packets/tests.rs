use super::*;
use crate::page::{parse_page, write_page};
use crate::testing::paginate;

/// A packet as (serial, bytes, granule, first, last).
type Got = (u32, Vec<u8>, Option<u64>, bool, bool);

/// Every packet from `pages`, and how many were dropped.
fn packets(pages: &[Vec<u8>]) -> (Vec<Got>, u64) {
    let mut p = Packets::new(Limits::default());
    let mut out = Vec::new();
    for (i, page) in pages.iter().enumerate() {
        p.push(&parse_page(page).unwrap(), i as u64).unwrap();
        while let Some(k) = p.pop() {
            out.push((k.serial, k.data.to_vec(), k.granule, k.first, k.last));
        }
    }
    (out, p.dropped())
}

fn packet(len: usize, seed: u8) -> Vec<u8> {
    (0..len)
        .map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed))
        .collect()
}

#[test]
fn puts_packets_back_together_across_pages() {
    let lens = [30, 255, 510, 0, 1000, 7, 254, 256];
    let made: Vec<Vec<u8>> = lens
        .iter()
        .enumerate()
        .map(|(i, &l)| packet(l, i as u8))
        .collect();
    let refs: Vec<&[u8]> = made.iter().map(Vec::as_slice).collect();
    for segments in [1, 2, 3, 255] {
        let (got, dropped) = packets(&paginate(9, &refs, segments));
        assert_eq!(dropped, 0);
        let bytes: Vec<_> = got.iter().map(|g| g.1.clone()).collect();
        assert_eq!(bytes, made, "{segments} segments a page");
        assert!(got[0].3 && got.iter().skip(1).all(|g| !g.3));
        assert!(got.last().unwrap().4 && got.iter().rev().skip(1).all(|g| !g.4));
        // Each page's granule (packets ended so far) goes to the last packet ending on it.
        for (i, g) in got.iter().enumerate() {
            assert!(g.2.is_none() || g.2 == Some(i as u64 + 1));
        }
        assert_eq!(got.last().unwrap().2, Some(lens.len() as u64));
    }
}

#[test]
fn keeps_interleaved_streams_apart() {
    let a: Vec<Vec<u8>> = (0..4).map(|i| packet(300, i)).collect();
    let b: Vec<Vec<u8>> = (0..4).map(|i| packet(100, 100 + i)).collect();
    let pa = paginate(1, &a.iter().map(Vec::as_slice).collect::<Vec<_>>(), 1);
    let pb = paginate(2, &b.iter().map(Vec::as_slice).collect::<Vec<_>>(), 1);
    let mut pages = Vec::new();
    for i in 0..pa.len().max(pb.len()) {
        pages.extend(pa.get(i).cloned());
        pages.extend(pb.get(i).cloned());
    }
    let (got, dropped) = packets(&pages);
    assert_eq!(dropped, 0);
    let of = |s: u32| {
        got.iter()
            .filter(|g| g.0 == s)
            .map(|g| g.1.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!((of(1), of(2)), (a, b));
}

#[test]
fn drops_a_packet_that_lost_a_page() {
    let made: Vec<Vec<u8>> = (0..3).map(|i| packet(600, i)).collect();
    let refs: Vec<&[u8]> = made.iter().map(Vec::as_slice).collect();
    let mut pages = paginate(5, &refs, 2);
    // Packets of 600 bytes take lacing values 255, 255 and 90, two a page: the second page
    // holds the first packet's end and the second's start, so both are lost with it.
    pages.remove(1);
    let (got, dropped) = packets(&pages);
    assert!(
        got.iter()
            .map(|g| g.1.clone())
            .eq(made[2..].iter().cloned())
    );
    assert_eq!(dropped, 1);
}

#[test]
fn a_new_first_page_of_a_serial_starts_a_new_stream() {
    let one: Vec<&[u8]> = vec![b"head", b"body"];
    let mut pages = paginate(3, &one, 255);
    pages.extend(paginate(3, &one, 255));
    let (got, dropped) = packets(&pages);
    let firsts: Vec<bool> = got.iter().map(|g| g.3).collect();
    assert_eq!((firsts, dropped), (vec![true, false, true, false], 0));
}

#[test]
fn joining_a_stream_midway_drops_its_leading_piece_without_counting_it() {
    let made: Vec<Vec<u8>> = (0..3).map(|i| packet(400, i)).collect();
    let refs: Vec<&[u8]> = made.iter().map(Vec::as_slice).collect();
    let pages = paginate(5, &refs, 2);
    let (got, dropped) = packets(&pages[1..]);
    assert_eq!(
        got.iter().map(|g| g.1.clone()).collect::<Vec<_>>(),
        made[1..]
    );
    assert_eq!(dropped, 0);
}

#[test]
fn a_packet_longer_than_an_allocation_may_be_is_refused() {
    let limits = Limits {
        max_allocation: 600,
        ..Limits::default()
    };
    let big = packet(1000, 0);
    let pages = paginate(5, &[&big], 255);
    let mut p = Packets::new(limits);
    let page = parse_page(&pages[0]).unwrap();
    assert!(matches!(p.push(&page, 0), Err(Error::TooLarge { .. })));
}

#[test]
fn a_page_that_doesnt_continue_an_open_packet_drops_it() {
    let mut pages = vec![write_page(2, None, 5, 0, &[255], &[1; 255])];
    pages.push(write_page(0, Some(1), 5, 1, &[3], b"new"));
    let (got, dropped) = packets(&pages);
    assert_eq!(
        got.iter().map(|g| g.1.clone()).collect::<Vec<_>>(),
        [b"new".to_vec()]
    );
    assert_eq!(dropped, 1);
}
