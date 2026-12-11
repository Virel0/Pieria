//! EBML's building blocks, from RFC 8794: variable-size integers (section 4), element IDs
//! (section 5), element sizes (section 6), and the value types (section 7).

use pieria_core::{Error, Limits, Source, read_exact_at};

/// The longest element header Pieria reads: a four-byte ID and an eight-byte size.
const MAX_HEADER: usize = 12;

/// An element's header: its ID, where its data starts, and how long the data is (None for an
/// element of unknown size, which only a segment or a cluster may be).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Header {
    pub id: u32,
    pub data_at: u64,
    pub size: Option<u64>,
}

impl Header {
    /// Where the element ends, if its size is known.
    pub fn end(&self) -> Option<u64> {
        self.size.and_then(|size| self.data_at.checked_add(size))
    }
}

/// An element inside a parent read whole: its ID, its data, and where the data starts.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Child<'a> {
    pub id: u32,
    pub body: &'a [u8],
    pub at: u64,
}

/// The elements one after another in `data`, which starts at byte `base` of the file. After an
/// error it yields nothing more.
pub(crate) fn children(data: &[u8], base: u64) -> Children<'_> {
    Children { data, pos: 0, base }
}

pub(crate) struct Children<'a> {
    data: &'a [u8],
    pos: usize,
    base: u64,
}

impl<'a> Iterator for Children<'a> {
    type Item = Result<Child<'a>, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        let rest = self.data.get(self.pos..).filter(|rest| !rest.is_empty())?;
        match self.child(rest) {
            Ok((child, len)) => {
                self.pos = self.pos.saturating_add(len);
                Some(Ok(child))
            }
            Err(e) => {
                self.pos = self.data.len();
                Some(Err(e))
            }
        }
    }
}

impl<'a> Children<'a> {
    /// The element at the start of `rest`, and how many bytes it takes with its header.
    fn child(&self, rest: &'a [u8]) -> Result<(Child<'a>, usize), Error> {
        let at = self.base.saturating_add(as_u64(self.pos));
        let (id, id_len) = element_id(rest, at)?;
        let size_at = at.saturating_add(as_u64(id_len));
        let (size, size_len) = element_size(rest.get(id_len..).unwrap_or(&[]), size_at)?;
        let Some(size) = size else {
            return Err(Error::Invalid {
                at,
                what: "an element of unknown size inside another element",
            });
        };
        let start = id_len.saturating_add(size_len);
        let end = usize::try_from(size)
            .ok()
            .and_then(|size| start.checked_add(size))
            .filter(|&end| end <= rest.len())
            .ok_or(Error::Invalid {
                at,
                what: "an element running past the end of its parent",
            })?;
        let child = Child {
            id,
            body: rest.get(start..end).unwrap_or(&[]),
            at: at.saturating_add(as_u64(start)),
        };
        Ok((child, end))
    }
}

/// The header of the element at byte `at` of `source`.
pub(crate) fn read_header<S: Source + ?Sized>(source: &S, at: u64) -> Result<Header, Error> {
    let mut buf = [0; MAX_HEADER];
    let mut have = 0;
    while let Some(rest) = buf.get_mut(have..).filter(|rest| !rest.is_empty()) {
        let offset = at.saturating_add(as_u64(have));
        match source.read_at(offset, rest) {
            Ok(0) => break,
            Ok(n) => have = have.saturating_add(n),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => {
                return Err(Error::Read {
                    at: offset,
                    kind: e.kind(),
                });
            }
        }
    }
    let read = buf.get(..have).unwrap_or(&[]);
    let (id, id_len) = element_id(read, at)?;
    let size_at = at.saturating_add(as_u64(id_len));
    let (size, size_len) = element_size(read.get(id_len..).unwrap_or(&[]), size_at)?;
    Ok(Header {
        id,
        data_at: at.saturating_add(as_u64(id_len.saturating_add(size_len))),
        size,
    })
}

/// The whole data of an element of known size, within the limits.
pub(crate) fn read_body<S: Source + ?Sized>(
    source: &S,
    header: &Header,
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    let size = header.size.ok_or(Error::Unsupported {
        at: header.data_at,
        what: "an element of unknown size where its whole data is needed",
    })?;
    // A header can claim any size: check the source holds it before allocating for it.
    if let Some(total) = source.size()
        && header.data_at.saturating_add(size) > total
    {
        return Err(Error::Truncated { at: total });
    }
    let mut body = vec![0; limits.allocation(size, header.data_at)?];
    read_exact_at(source, header.data_at, &mut body)?;
    Ok(body)
}

/// An element ID at the start of `buf` (byte `at` of the file), and how many bytes it takes.
/// IDs keep their length marker; Matroska's are one to four bytes long. An ID's data bits may
/// not all be ones, nor all zeros except in 0x80, which RFC 9559 (section 4.2) made legal
/// because deployed Matroska files use it.
fn element_id(buf: &[u8], at: u64) -> Result<(u32, usize), Error> {
    let (value, width) = vint(buf, at, 4, "an element ID longer than four bytes")?;
    let data = value & data_mask(width);
    if (data == 0 && value != 0x80) || data == data_mask(width) {
        return Err(Error::Invalid {
            at,
            what: "a reserved element ID",
        });
    }
    Ok((u32::try_from(value).unwrap_or(u32::MAX), width))
}

/// An element's data size at the start of `buf`, and how many bytes it takes; None when every
/// data bit is set, which means the size is unknown.
fn element_size(buf: &[u8], at: u64) -> Result<(Option<u64>, usize), Error> {
    let (value, width) = vint(buf, at, 8, "an element size longer than eight bytes")?;
    let data = value & data_mask(width);
    Ok(((data != data_mask(width)).then_some(data), width))
}

/// A variable-size integer at the start of `buf`, marker included, and its width in bytes.
fn vint(buf: &[u8], at: u64, max: usize, too_long: &'static str) -> Result<(u64, usize), Error> {
    let first = *buf.first().ok_or(Error::Truncated { at })?;
    let width = usize::try_from(first.leading_zeros())
        .unwrap_or(usize::MAX)
        .saturating_add(1);
    if width > max {
        return Err(Error::Invalid { at, what: too_long });
    }
    let bytes = buf.get(..width).ok_or(Error::Truncated {
        at: at.saturating_add(as_u64(buf.len())),
    })?;
    Ok((bytes.iter().fold(0, |v, b| (v << 8) | u64::from(*b)), width))
}

/// A variable-size integer's value at the start of `buf`, marker removed, and its width in bytes
/// (up to eight), as a block's track number and lace sizes are coded.
pub(crate) fn number(buf: &[u8], at: u64) -> Result<(u64, usize), Error> {
    let (value, width) = vint(buf, at, 8, "a number longer than eight bytes")?;
    Ok((value & data_mask(width), width))
}

/// The bits of a `width`-byte variable-size integer that hold its value.
fn data_mask(width: usize) -> u64 {
    (1u64 << (7 * width.min(8))) - 1
}

/// An unsigned integer element: zero to eight bytes, big-endian.
pub(crate) fn uint(body: &[u8], at: u64) -> Result<u64, Error> {
    if body.len() > 8 {
        return Err(Error::Invalid {
            at,
            what: "an unsigned integer longer than eight bytes",
        });
    }
    Ok(body.iter().fold(0, |v, b| (v << 8) | u64::from(*b)))
}

/// A signed integer element: zero to eight bytes, big-endian two's complement.
pub(crate) fn sint(body: &[u8], at: u64) -> Result<i64, Error> {
    let unsigned = uint(body, at)?;
    let unused = 64 - 8 * u32::try_from(body.len()).unwrap_or(8);
    // Shifting the value to the top and back carries its sign bit down.
    Ok((unsigned << unused.min(63)) as i64 >> unused.min(63))
}

/// A float element: zero bytes (0.0), or a four- or eight-byte IEEE 754 number, big-endian.
pub(crate) fn float(body: &[u8], at: u64) -> Result<f64, Error> {
    match body.len() {
        0 => Ok(0.0),
        4 => Ok(f64::from(f32::from_bits(uint(body, at)? as u32))),
        8 => Ok(f64::from_bits(uint(body, at)?)),
        _ => Err(Error::Invalid {
            at,
            what: "a float that isn't zero, four or eight bytes long",
        }),
    }
}

/// A string element: printable ASCII, maybe padded with zero bytes at the end.
pub(crate) fn string(body: &[u8], at: u64) -> Result<String, Error> {
    let text = trim_nul(body);
    if !text.iter().all(|b| (0x20..=0x7E).contains(b)) {
        return Err(Error::Invalid {
            at,
            what: "a string element with a byte outside printable ASCII",
        });
    }
    Ok(text.iter().map(|&b| char::from(b)).collect())
}

/// A UTF-8 element, maybe padded with zero bytes at the end.
pub(crate) fn utf8(body: &[u8], at: u64) -> Result<String, Error> {
    String::from_utf8(trim_nul(body).to_vec()).map_err(|_| Error::Invalid {
        at,
        what: "a UTF-8 element that isn't valid UTF-8",
    })
}

/// A 16-byte UUID, as Matroska's segment links give them; None if `body` isn't 16 bytes, or is
/// all zeros, which RFC 9559 rules out.
pub(crate) fn uuid(body: &[u8]) -> Option<[u8; 16]> {
    let uuid: [u8; 16] = body.try_into().ok()?;
    (uuid != [0; 16]).then_some(uuid)
}

/// A 0-or-1 flag; anything else nonzero counts as set.
pub(crate) fn flag(body: &[u8], at: u64) -> Result<bool, Error> {
    Ok(uint(body, at)? != 0)
}

fn trim_nul(body: &[u8]) -> &[u8] {
    let end = body
        .iter()
        .rposition(|&b| b != 0)
        .map_or(0, |i| i.saturating_add(1));
    body.get(..end).unwrap_or(&[])
}

/// A length as a `u64`; lengths always fit.
pub(crate) fn as_u64(n: usize) -> u64 {
    u64::try_from(n).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests;
