use std::ffi::OsStr;
use std::io::{self, Read};
use std::path::PathBuf;

use pieria_core::Limits;
use pieria_headers::av1::temporal_units;

use super::*;

/// A reader that gives at most three bytes a call, to split OBUs and frames across reads.
struct Trickle<'a>(&'a [u8]);

impl Read for Trickle<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let n = out.len().min(self.0.len()).min(3);
        out[..n].copy_from_slice(&self.0[..n]);
        self.0 = &self.0[n..];
        Ok(n)
    }
}

/// Every temporal unit of `data` in `container`, read a few bytes at a time, each at most
/// `most` bytes.
fn units(data: &[u8], container: Container, most: usize) -> io::Result<Vec<Vec<u8>>> {
    let mut reader = TemporalUnits::new(Trickle(data), container, most);
    let mut all = Vec::new();
    while let Some(unit) = reader.next_unit()? {
        all.push(unit);
    }
    assert_eq!(reader.bytes, data.len() as u64);
    Ok(all)
}

/// An AV1 stream of `pieria-headers`' tests, in the low overhead bitstream format.
fn stream(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-headers/tests/files/av1")
        .join(format!("{name}.obu"));
    std::fs::read(path).unwrap()
}

/// `units` as an IVF file: its 32-byte header, then each unit after its size and timestamp.
fn ivf(units: &[&[u8]], fourcc: &[u8; 4]) -> Vec<u8> {
    let mut out = b"DKIF".to_vec();
    out.extend([0, 0, 32, 0]);
    out.extend(fourcc);
    out.extend([64, 0, 64, 0, 24, 0, 0, 0, 1, 0, 0, 0]);
    out.extend((units.len() as u32).to_le_bytes());
    out.extend([0; 4]);
    for (i, unit) in units.iter().enumerate() {
        out.extend((unit.len() as u32).to_le_bytes());
        out.extend((i as u64).to_le_bytes());
        out.extend(*unit);
    }
    out
}

#[test]
fn tells_av1_by_name_then_by_its_first_bytes() {
    let container = |name: &str, head: &[u8]| super::container(OsStr::new(name), head);
    assert_eq!(container("in.obu", b""), Some(Container::Obu));
    assert_eq!(container("in.AV1", b""), Some(Container::Obu));
    assert_eq!(container("in.ivf", b""), Some(Container::Ivf));
    assert_eq!(container("in", b"DKIF\0\0 \0AV01"), Some(Container::Ivf));
    assert_eq!(container("in", &[0x12, 0x00, 0x0A]), Some(Container::Obu));
    assert_eq!(container("in", &[0, 0, 0, 1, 0x67]), None);
    assert_eq!(container("in.h264", &[0x12, 0x00]), Some(Container::Obu));
    assert_eq!(container("in", b""), None);
}

/// Temporal units read from a stream of OBUs are those `pieria-headers` splits it into; read
/// from the same units in IVF, they are the same.
#[test]
fn reads_temporal_units_as_the_headers_crate_splits_them() {
    for name in ["access", "tiles", "grain"] {
        let data = stream(name);
        let want = temporal_units(&data, &Limits::default()).unwrap();
        let got = units(&data, Container::Obu, 1 << 20).unwrap();
        assert_eq!(got, want, "{name}");
        let got = units(&ivf(&want, b"AV01"), Container::Ivf, 1 << 20).unwrap();
        assert_eq!(got, want, "{name} in IVF");
    }
}

/// An IVF file whose header names VP9 is read a frame at a time, and marked as VP9.
#[test]
fn reads_vp9_from_ivf() {
    let frames: [&[u8]; 2] = [&[1, 2, 3], &[4, 5]];
    let mut reader = TemporalUnits::new(
        io::Cursor::new(ivf(&frames, b"VP90")),
        Container::Ivf,
        1 << 20,
    );
    assert_eq!(reader.next_unit().unwrap(), Some(frames[0].to_vec()));
    assert!(reader.vp9);
    assert_eq!(reader.next_unit().unwrap(), Some(frames[1].to_vec()));
    assert_eq!(reader.next_unit().unwrap(), None);
    let mut av1 = TemporalUnits::new(
        io::Cursor::new(ivf(&frames, b"AV01")),
        Container::Ivf,
        1 << 20,
    );
    av1.next_unit().unwrap();
    assert!(!av1.vp9);
}

/// What isn't an AV1 stream in its container is refused: an OBU without its size, one cut
/// short, an IVF file of another codec, a unit past the limit.
#[test]
fn refuses_what_its_container_does_not_hold() {
    let invalid = |r: io::Result<Vec<Vec<u8>>>| {
        assert_eq!(r.map_err(|e| e.kind()), Err(io::ErrorKind::InvalidData));
    };
    invalid(units(&[0x10, 0x00], Container::Obu, 1 << 20));
    invalid(units(&[0x12, 0x05, 0x00], Container::Obu, 1 << 20));
    let data = stream("access");
    let want = temporal_units(&data, &Limits::default()).unwrap();
    invalid(units(&ivf(&want, b"VP80"), Container::Ivf, 1 << 20));
    let largest = want.iter().map(|u| u.len()).max().unwrap();
    invalid(units(&data, Container::Obu, largest - 1));
    invalid(units(&ivf(&want, b"AV01"), Container::Ivf, largest - 1));
    let mut cut = ivf(&want, b"AV01");
    cut.truncate(cut.len() - 1);
    invalid(units(&cut, Container::Ivf, 1 << 20));
}

#[test]
fn keeps_ivfs_time_base_and_timestamps() {
    let data = ivf(&[&[0x12, 0x00], &[0x12, 0x00], &[0x12, 0x00]], b"AV01");
    let mut units = TemporalUnits::new(Trickle(&data), Container::Ivf, 1 << 20);
    while units.next_unit().unwrap().is_some() {}
    let stamps = units.stamps.borrow();
    // A time base of 1/24 (its denominator first in the header), a timestamp per frame.
    assert_eq!(stamps.tick, (1, 24));
    assert_eq!(stamps.pts, [0, 1, 2]);
}
