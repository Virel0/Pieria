use std::cell::Cell;

use super::*;

/// Counts the reads that reach it.
struct Counting<'a> {
    data: &'a [u8],
    reads: Cell<usize>,
}

impl Source for Counting<'_> {
    fn size(&self) -> Option<u64> {
        self.data.size()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        self.reads.set(self.reads.get() + 1);
        self.data.read_at(offset, buf)
    }
}

fn data() -> Vec<u8> {
    (0..200_000u32).map(|i| (i % 251) as u8).collect()
}

#[test]
fn serves_small_reads_from_one_window() {
    let data = data();
    let source = Counting {
        data: &data,
        reads: Cell::new(0),
    };
    let b = Buffered::new(&source);
    let mut buf = [0; 12];
    for at in (0..60_000).step_by(100) {
        assert_eq!(b.read_at(at, &mut buf).unwrap(), 12);
        assert_eq!(buf[0], data[usize::try_from(at).unwrap()]);
    }
    assert_eq!(source.reads.get(), 1, "one window");
    // Past the window: one more.
    b.read_at(70_000, &mut buf).unwrap();
    assert_eq!((source.reads.get(), buf[0]), (2, data[70_000]));
}

#[test]
fn reads_large_buffers_straight_through_and_stops_at_the_end() {
    let data = data();
    let source = Counting {
        data: &data,
        reads: Cell::new(0),
    };
    let b = Buffered::new(&source);
    let mut big = vec![0; WINDOW];
    assert_eq!(b.read_at(10, &mut big).unwrap(), WINDOW);
    assert_eq!(big[..4], data[10..14]);
    let mut buf = [0; 12];
    assert_eq!(b.read_at(199_995, &mut buf).unwrap(), 5);
    assert_eq!(b.read_at(199_998, &mut buf).unwrap(), 2, "from the window");
    // The big read, then the window: its 5 bytes and a read finding the end.
    assert_eq!(source.reads.get(), 3);
    assert_eq!(b.read_at(200_000, &mut buf).unwrap(), 0);
    assert_eq!(b.size(), Some(200_000));
}

/// Hands out at most 100 bytes a read, as some sources do.
struct Dribbling<'a>(&'a [u8]);

impl Source for Dribbling<'_> {
    fn size(&self) -> Option<u64> {
        self.0.size()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        let n = buf.len().min(100);
        self.0.read_at(offset, &mut buf[..n])
    }
}

#[test]
fn fills_the_window_from_a_source_that_reads_little_at_a_time() {
    let data = data();
    let source = Dribbling(&data);
    let b = Buffered::new(&source);
    let mut buf = [0; 12];
    assert_eq!(b.read_at(5_000, &mut buf).unwrap(), 12);
    assert_eq!(buf[..], data[5_000..5_012]);
}

/// Asks for small windows, as a source whose every byte counts.
struct Sparing<'a>(Counting<'a>);

impl Source for Sparing<'_> {
    fn size(&self) -> Option<u64> {
        self.0.size()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        assert!(buf.len() <= 512, "no more than it asked for");
        self.0.read_at(offset, buf)
    }

    fn read_ahead(&self) -> usize {
        512
    }
}

#[test]
fn reads_no_further_ahead_than_the_source_asks() {
    let data = data();
    let source = Sparing(Counting {
        data: &data,
        reads: Cell::new(0),
    });
    let inner = Buffered::new(&source);
    let b = Buffered::new(&inner);
    let mut buf = [0; 12];
    for at in (0..1000).step_by(10) {
        assert_eq!(b.read_at(at, &mut buf).unwrap(), 12);
        assert_eq!(buf[0], data[usize::try_from(at).unwrap()]);
    }
    assert_eq!(source.0.reads.get(), 2);
    assert_eq!(b.read_at(199_995, &mut buf).unwrap(), 5);
    assert_eq!(b.read_at(199_998, &mut buf).unwrap(), 2, "from the window");
}
