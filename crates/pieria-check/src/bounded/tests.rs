use std::cell::{Cell, RefCell};

use pieria_core::{Buffered, read_exact_at};

use super::*;

/// Notes every read that reaches it.
struct Noting {
    data: Vec<u8>,
    asked: RefCell<Vec<(u64, usize)>>,
    fails: Cell<bool>,
}

impl Noting {
    fn new(len: usize) -> Self {
        Self {
            data: (0..len).map(|i| (i % 251) as u8).collect(),
            asked: RefCell::new(Vec::new()),
            fails: Cell::new(false),
        }
    }

    fn bytes(&self) -> u64 {
        let size = self.data.len() as u64;
        let sent = |&(at, n): &(u64, usize)| (at + n as u64).min(size).saturating_sub(at);
        self.asked.borrow().iter().map(sent).sum()
    }
}

impl Source for Noting {
    fn size(&self) -> Option<u64> {
        self.data.size()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        if self.fails.get() {
            return Err(io::ErrorKind::ConnectionReset.into());
        }
        self.asked.borrow_mut().push((offset, buf.len()));
        self.data.read_at(offset, buf)
    }
}

fn bounded(source: &Noting, most: u64) -> Bounded<'_, Noting> {
    Bounded::new(source, most, Duration::from_secs(3600), Instant::now())
}

#[test]
fn what_was_read_is_kept_and_counted_as_it_was_asked_for() {
    let source = Noting::new(1_000_000);
    let b = bounded(&source, u64::MAX);
    let mut buf = [0; 100];
    read_exact_at(&b, 500_000, &mut buf).unwrap();
    assert_eq!(buf[..], source.data[500_000..500_100]);
    read_exact_at(&b, 500_010, &mut buf).unwrap();
    assert_eq!(buf[..], source.data[500_010..500_110]);
    assert_eq!(source.asked.borrow().len(), 1);
    // Across pages, past the end, and a long read in few pieces.
    let mut long = vec![0; 300_000];
    read_exact_at(&b, 3, &mut long).unwrap();
    assert_eq!(long[..], source.data[3..300_003]);
    assert!(source.asked.borrow().len() <= 4);
    assert_eq!(b.read_at(999_990, &mut buf).unwrap(), 10);
    assert_eq!(b.read_at(1_000_000, &mut buf).unwrap(), 0);
    let (used, reads) = b.count();
    assert_eq!(
        (used, reads),
        (source.bytes(), source.asked.borrow().len() as u64)
    );
}

#[test]
fn a_buffered_reader_of_scattered_headers_takes_a_page_each() {
    let source = Noting::new(10_000_000);
    let b = bounded(&source, u64::MAX);
    let buffered = Buffered::new(&b);
    let mut header = [0; 12];
    for at in (0..10_000_000).step_by(100_000) {
        read_exact_at(&buffered, at, &mut header).unwrap();
    }
    assert!(b.count().0 <= 115 * PAGE as u64, "{}", b.count().0);
}

#[test]
fn no_more_is_read_than_allowed() {
    for most in [0, 1, 8191, 8192, 100_000, 262_144] {
        let source = Noting::new(1_000_000);
        let b = bounded(&source, most);
        let mut buf = vec![0; 900_000];
        assert!(read_exact_at(&b, 0, &mut buf).is_err());
        assert_eq!(b.stopped(), Some(Stop::Bytes));
        assert!(source.bytes() <= most, "{most}");
        assert_eq!(b.count().0, source.bytes());
        // What was read can still be read.
        if most >= 8192 {
            assert!(read_exact_at(&b, 0, &mut buf[..8192]).is_ok());
        }
    }
}

#[test]
fn each_part_has_its_share() {
    let source = Noting::new(1_000_000);
    let b = bounded(&source, 100_000);
    let mut buf = vec![0; 200_000];
    b.allow(40_000);
    assert!(read_exact_at(&b, 0, &mut buf).is_err());
    assert_eq!(b.stopped(), Some(Stop::Bytes));
    b.allow(20_000);
    assert_eq!(b.stopped(), None);
    assert!(read_exact_at(&b, 500_000, &mut buf[..10_000]).is_ok());
    b.allow(u64::MAX);
    assert!(read_exact_at(&b, 600_000, &mut buf).is_err());
    assert!(source.bytes() <= 100_000);
    assert_eq!(b.left(), 100_000 - source.bytes());
}

#[test]
fn time_that_is_up_and_a_source_that_fails_end_it_all() {
    let source = Noting::new(1_000_000);
    let b = Bounded::new(&source, u64::MAX, Duration::ZERO, Instant::now());
    let mut buf = [0; 10];
    assert!(read_exact_at(&b, 0, &mut buf).is_err());
    b.allow(u64::MAX);
    assert_eq!(b.stopped(), Some(Stop::Time));
    assert_eq!(b.count(), (0, 0));

    let b = bounded(&source, u64::MAX);
    source.fails.set(true);
    assert!(read_exact_at(&b, 0, &mut buf).is_err());
    source.fails.set(false);
    b.allow(u64::MAX);
    assert_eq!(
        b.stopped(),
        Some(Stop::Source(0, io::ErrorKind::ConnectionReset))
    );
    assert!(read_exact_at(&b, 0, &mut buf).is_err());
}

#[test]
fn little_is_kept_of_much_read() {
    let source = Noting::new(KEPT + KEPT / 4);
    let b = bounded(&source, u64::MAX);
    let mut buf = vec![0; RUN];
    for at in (0..source.data.len() as u64).step_by(RUN) {
        b.read_at(at, &mut buf).unwrap();
    }
    assert!(b.state().kept <= KEPT);
    let kept: usize = b.state().pages.values().map(|p| p.bytes.len()).sum();
    assert_eq!(kept, b.state().kept);
}
