// Ported from libmpcdec, Copyright (c) 2005-2009, The Musepack Development Team, under the
// 3-clause BSD licence in this crate's LICENSE-MUSEPACK.
//! Finding a Musepack file's header and, in stream version 8, its packets. The file may start
//! with an ID3v2 tag, and end with tags, which nothing here needs.

use pieria_core::{Error, Limits, Source};

use crate::bits::Bits;
use crate::header::{Gain, Info, varint};

/// The most of a header packet that is read.
const HEAD: usize = 64;

/// A Musepack file, opened: what its headers say, and where its sound is.
#[derive(Debug, Clone, Copy)]
pub struct File {
    /// What the headers say of the sound.
    pub info: Info,
    /// Where the words that version 7's header and frames are in start, or the first of version
    /// 8's packets with sound.
    pub(crate) start: u64,
}

/// A packet of stream version 8.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Packet {
    pub(crate) key: [u8; 2],
    /// Where what it holds starts, and how long that is.
    pub(crate) from: u64,
    pub(crate) len: u64,
}

impl Packet {
    /// The packet at `at`; `None` where the file ends before it.
    pub(crate) fn at<S: Source + ?Sized>(source: &S, at: u64) -> Result<Option<Self>, Error> {
        let mut head = [0u8; 11];
        let got = read_up_to(source, at, &mut head)?;
        let head = head.get(..got).unwrap_or_default();
        let Some(&[a, b, _]) = head.first_chunk::<3>() else {
            return Ok(None);
        };
        let mut bits = Bits::new(head.get(2..).unwrap_or_default());
        let size = varint(&mut bits);
        let taken = 2 + bits.position() as u64 / 8;
        let whole = |size: &u64| *size >= taken && at.checked_add(*size).is_some();
        match size.filter(whole) {
            Some(size) if a.is_ascii_uppercase() && b.is_ascii_uppercase() => Ok(Some(Self {
                key: [a, b],
                from: at + taken,
                len: size - taken,
            })),
            _ => Err(Error::Invalid {
                at,
                what: "a Musepack packet",
            }),
        }
    }

    /// Where the packet after it starts.
    pub(crate) fn end(&self) -> u64 {
        self.from + self.len
    }
}

/// Opens the Musepack file in `source`, within `limits`.
pub fn read<S: Source + ?Sized>(source: &S, limits: &Limits) -> Result<File, Error> {
    let mut head = [0u8; HEAD];
    read_up_to(source, 0, &mut head)?;
    let at = after_id3(&head);
    let got = read_up_to(source, at, &mut head)?;
    let head = head.get_mut(..got).unwrap_or_default();
    match head.split_first_chunk_mut::<4>() {
        Some((&mut [b'M', b'P', b'+', version], words)) => {
            if version & 15 != 7 {
                return Err(Error::Unsupported {
                    at,
                    what: "a Musepack stream version other than 7 and 8",
                });
            }
            if words.len() < 24 {
                return Err(Error::Truncated {
                    at: at + got as u64,
                });
            }
            swap(words);
            Ok(File {
                info: Info::sv7(words, at)?,
                start: at + 4,
            })
        }
        Some((&mut [b'M', b'P', b'C', b'K'], _)) => packets(source, at + 4, limits),
        _ => Err(Error::Invalid {
            at,
            what: "no Musepack header",
        }),
    }
}

/// Reads version 8's packets from `at` up to the first with sound.
fn packets<S: Source + ?Sized>(source: &S, mut at: u64, limits: &Limits) -> Result<File, Error> {
    let (mut info, mut gain) = (None, Gain::default());
    let mut data = [0u8; HEAD];
    let mut passed = 0;
    while let Some(packet) = Packet::at(source, at)? {
        limits.elements(passed, at)?;
        let len = packet.len.min(HEAD as u64) as usize;
        let held = data.get_mut(..len).unwrap_or_default();
        match &packet.key {
            b"AP" | b"SE" => break,
            b"SH" => {
                let got = read_up_to(source, packet.from, held)?;
                let held = held.get(..got).unwrap_or_default();
                info = Some(Info::sv8(held, packet.from)?);
            }
            b"RG" => {
                let got = read_up_to(source, packet.from, held)?;
                gain = Gain::sv8(held.get(..got).unwrap_or_default());
            }
            _ => {}
        }
        at = packet.end();
        passed += 1;
    }
    let info = info.ok_or(Error::Invalid {
        at,
        what: "a Musepack file without a stream header",
    })?;
    Ok(File {
        info: Info { gain, ..info },
        start: at,
    })
}

/// Where the ID3v2 tag `head` starts with ends, or 0 without one.
fn after_id3(head: &[u8]) -> u64 {
    let Some(&[b'I', b'D', b'3', _, _, flags, a, b, c, d]) = head.first_chunk::<10>() else {
        return 0;
    };
    let size = [a, b, c, d]
        .iter()
        .fold(0u64, |size, &byte| size << 7 | u64::from(byte & 0x7F));
    size + if flags & 0x10 != 0 { 20 } else { 10 }
}

/// Turns version 7's words, stored lowest byte first, to have their bits in the order they're
/// read in.
pub(crate) fn swap(words: &mut [u8]) {
    for word in words.as_chunks_mut::<4>().0 {
        word.reverse();
    }
}

/// Reads what there is at `at` into `buf`, up to its length.
pub(crate) fn read_up_to<S: Source + ?Sized>(
    source: &S,
    at: u64,
    buf: &mut [u8],
) -> Result<usize, Error> {
    let mut got = 0;
    while let Some(rest) = buf.get_mut(got..).filter(|r| !r.is_empty()) {
        let offset = at.saturating_add(got as u64);
        match source.read_at(offset, rest) {
            Ok(0) => break,
            Ok(n) => got += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => {
                return Err(Error::Read {
                    at: offset,
                    kind: e.kind(),
                });
            }
        }
    }
    Ok(got)
}
