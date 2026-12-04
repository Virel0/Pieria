use std::cell::Cell;
use std::io::Write as _;

use super::*;

#[test]
fn a_byte_slice_reads_what_it_has_and_nothing_past_its_end() {
    let data: &[u8] = b"pieria";
    assert_eq!(data.size(), Some(6));
    let mut buf = [0; 4];
    assert_eq!(data.read_at(2, &mut buf).unwrap(), 4);
    assert_eq!(&buf, b"eria");
    assert_eq!(data.read_at(4, &mut buf).unwrap(), 2);
    assert_eq!(&buf[..2], b"ia");
    assert_eq!(data.read_at(6, &mut buf).unwrap(), 0);
    assert_eq!(data.read_at(u64::MAX, &mut buf).unwrap(), 0);
}

#[test]
fn read_exact_at_says_where_the_data_ran_out() {
    let data = b"pieria".to_vec();
    let mut buf = [0; 3];
    read_exact_at(&data, 3, &mut buf).unwrap();
    assert_eq!(&buf, b"ria");
    let mut long = [0; 4];
    assert_eq!(
        read_exact_at(&data, 4, &mut long),
        Err(Error::Truncated { at: 6 })
    );
    assert_eq!(read_exact_at(&data, 99, &mut []), Ok(()));
}

/// A source that hands out one byte per read, is interrupted on every other call, and fails
/// for good at byte 5.
struct Awkward {
    calls: Cell<u32>,
}

impl Source for Awkward {
    fn size(&self) -> Option<u64> {
        None
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        self.calls.set(self.calls.get() + 1);
        if self.calls.get().is_multiple_of(2) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        if offset >= 5 {
            return Err(io::ErrorKind::ConnectionReset.into());
        }
        buf[0] = offset as u8;
        Ok(1)
    }
}

#[test]
fn read_exact_at_keeps_going_through_short_and_interrupted_reads() {
    let source = Awkward {
        calls: Cell::new(0),
    };
    let mut buf = [0; 4];
    read_exact_at(&source, 1, &mut buf).unwrap();
    assert_eq!(buf, [1, 2, 3, 4]);
    let mut past = [0; 4];
    assert_eq!(
        read_exact_at(&source, 3, &mut past),
        Err(Error::Read {
            at: 5,
            kind: io::ErrorKind::ConnectionReset
        })
    );
}

#[test]
fn a_file_reads_at_an_offset() {
    let path = std::env::temp_dir().join(format!("pieria-source-{}", std::process::id()));
    std::fs::File::create(&path)
        .unwrap()
        .write_all(b"pieria")
        .unwrap();
    let file = std::fs::File::open(&path).unwrap();
    let mut buf = [0; 3];
    let read = read_exact_at(&file, 3, &mut buf);
    let size = file.size();
    std::fs::remove_file(&path).unwrap();
    read.unwrap();
    assert_eq!(&buf, b"ria");
    assert_eq!(size, Some(6));
}
