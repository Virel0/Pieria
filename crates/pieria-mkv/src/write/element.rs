//! EBML elements as RFC 8794 codes them, for writing: element IDs (section 5), data sizes
//! (section 6) and the value types (section 7), appended to a buffer.

use pieria_core::Error;

/// A data size that says the element's size is unknown (section 6.2): eight bytes, every data
/// bit set. The writer puts it where a size is patched in later, so a file cut short still reads.
pub(crate) const UNKNOWN_SIZE: [u8; 8] = [0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF];

/// The largest size eight bytes hold: every data bit set but one, as all set means unknown.
const MAX_SIZE: u64 = (1 << 56) - 2;

/// Appends element ID `id`, which keeps its length marker as `ids` writes them: its bytes from
/// the first non-zero one.
pub(crate) fn id(out: &mut Vec<u8>, id: u32) {
    let bytes = id.to_be_bytes();
    let skip = usize::try_from(id.leading_zeros() / 8).unwrap_or(0);
    out.extend_from_slice(bytes.get(skip..).unwrap_or(&bytes));
}

/// Appends `value` as a variable-size integer in the fewest bytes whose data bits aren't all set
/// (section 4): an element's data size, or a block's track number or first lace size.
pub(crate) fn number(out: &mut Vec<u8>, value: u64) -> Result<(), Error> {
    let width = (1..=8)
        .find(|&w| value < (1u64 << (7 * w)) - 1)
        .ok_or_else(too_large)?;
    push_vint(out, value, width);
    Ok(())
}

/// `value` as an eight-byte variable-size integer, for a size patched in once known.
pub(crate) fn fixed_size(value: u64) -> Result<[u8; 8], Error> {
    if value > MAX_SIZE {
        return Err(too_large());
    }
    Ok((value | (1 << 56)).to_be_bytes())
}

/// Appends `value`, with its length marker, in `width` bytes.
pub(crate) fn push_vint(out: &mut Vec<u8>, value: u64, width: u32) {
    let marked = value | (1u64 << (7 * width));
    let bytes = marked.to_be_bytes();
    let skip = usize::try_from(8 - width).unwrap_or(0);
    out.extend_from_slice(bytes.get(skip..).unwrap_or(&bytes));
}

/// Appends an element's ID and the size of its data, `size` bytes, which the caller appends.
pub(crate) fn head(out: &mut Vec<u8>, element: u32, size: u64) -> Result<(), Error> {
    id(out, element);
    number(out, size)
}

/// Appends a binary element.
pub(crate) fn bytes(out: &mut Vec<u8>, element: u32, data: &[u8]) -> Result<(), Error> {
    head(out, element, as_u64(data.len()))?;
    out.extend_from_slice(data);
    Ok(())
}

/// Appends an unsigned integer element, big-endian in the fewest bytes, at least one.
pub(crate) fn uint(out: &mut Vec<u8>, element: u32, value: u64) -> Result<(), Error> {
    let bytes = value.to_be_bytes();
    let skip = usize::try_from(value.leading_zeros() / 8)
        .unwrap_or(0)
        .min(7);
    bytes_of(out, element, &bytes, skip)
}

/// Appends a signed integer element, big-endian two's complement in the fewest bytes.
pub(crate) fn sint(out: &mut Vec<u8>, element: u32, value: i64) -> Result<(), Error> {
    let bytes = value.to_be_bytes();
    // A leading byte can go while the next byte's top bit still carries the sign.
    let redundant = if value < 0 {
        value.leading_ones()
    } else {
        value.leading_zeros()
    };
    let skip = usize::try_from(redundant.saturating_sub(1) / 8)
        .unwrap_or(0)
        .min(7);
    bytes_of(out, element, &bytes, skip)
}

fn bytes_of(out: &mut Vec<u8>, element: u32, all: &[u8; 8], skip: usize) -> Result<(), Error> {
    bytes(out, element, all.get(skip..).unwrap_or(all))
}

/// Appends an eight-byte float element.
pub(crate) fn float(out: &mut Vec<u8>, element: u32, value: f64) -> Result<(), Error> {
    bytes(out, element, &value.to_be_bytes())
}

/// Appends a string element, which RFC 8794 limits to printable ASCII.
pub(crate) fn string(out: &mut Vec<u8>, element: u32, value: &str) -> Result<(), Error> {
    if !value.bytes().all(|b| (0x20..=0x7E).contains(&b)) {
        return Err(Error::Invalid {
            at: 0,
            what: "a string element with a byte outside printable ASCII",
        });
    }
    bytes(out, element, value.as_bytes())
}

/// Appends a UTF-8 element.
pub(crate) fn utf8(out: &mut Vec<u8>, element: u32, value: &str) -> Result<(), Error> {
    bytes(out, element, value.as_bytes())
}

/// Appends a 0-or-1 flag element.
pub(crate) fn flag(out: &mut Vec<u8>, element: u32, value: bool) -> Result<(), Error> {
    uint(out, element, u64::from(value))
}

/// Appends a master element whose children `children` appends.
pub(crate) fn master(
    out: &mut Vec<u8>,
    element: u32,
    children: impl FnOnce(&mut Vec<u8>) -> Result<(), Error>,
) -> Result<(), Error> {
    let mut body = Vec::new();
    children(&mut body)?;
    bytes(out, element, &body)
}

/// Appends a Void element (section 11.3.1) taking exactly `total` bytes, at least two: its size
/// is coded as wide as needed to make up the total.
pub(crate) fn void(out: &mut Vec<u8>, total: u64) -> Result<(), Error> {
    let (width, size) = (1..=8)
        .find_map(|w| {
            let size = total.checked_sub(1 + u64::from(w))?;
            (size < (1u64 << (7 * w)) - 1).then_some((w, size))
        })
        .ok_or(Error::Invalid {
            at: 0,
            what: "room for a void element of less than two bytes",
        })?;
    id(out, crate::ids::VOID);
    push_vint(out, size, width);
    out.resize(
        out.len().saturating_add(usize::try_from(size).unwrap_or(0)),
        0,
    );
    Ok(())
}

/// A length as a `u64`; lengths always fit.
pub(crate) fn as_u64(n: usize) -> u64 {
    u64::try_from(n).unwrap_or(u64::MAX)
}

fn too_large() -> Error {
    Error::Unsupported {
        at: 0,
        what: "an element of 64 PiB or more, past EBML's eight-byte sizes",
    }
}

#[cfg(test)]
mod tests;
