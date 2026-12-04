//! Building EBML by hand for tests: each element as its ID, an eight-byte size, and its body.

/// An element with `id` (marker bits included, as in `ids`) around `body`.
pub(crate) fn el(id: u32, body: &[u8]) -> Vec<u8> {
    let mut out: Vec<u8> = id
        .to_be_bytes()
        .into_iter()
        .skip_while(|b| *b == 0)
        .collect();
    out.push(0x01);
    out.extend_from_slice(&(body.len() as u64).to_be_bytes()[1..]);
    out.extend_from_slice(body);
    out
}

/// A master element holding `children`, already built.
pub(crate) fn master(id: u32, children: &[Vec<u8>]) -> Vec<u8> {
    el(id, &children.concat())
}

/// An unsigned integer element, in the fewest bytes.
pub(crate) fn uint(id: u32, value: u64) -> Vec<u8> {
    let bytes: Vec<u8> = value
        .to_be_bytes()
        .into_iter()
        .skip_while(|b| *b == 0)
        .collect();
    el(id, &bytes)
}

/// An eight-byte float element.
pub(crate) fn float(id: u32, value: f64) -> Vec<u8> {
    el(id, &value.to_be_bytes())
}

/// A text element.
pub(crate) fn text(id: u32, value: &str) -> Vec<u8> {
    el(id, value.as_bytes())
}
