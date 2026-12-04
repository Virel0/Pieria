//! Building atoms by hand for tests.

/// An atom of `kind` around `body`, with a 32-bit size.
pub(crate) fn atom(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut out = ((body.len() + 8) as u32).to_be_bytes().to_vec();
    out.extend_from_slice(kind);
    out.extend_from_slice(body);
    out
}

/// A full atom: version and flags, then `body`.
pub(crate) fn full(kind: &[u8; 4], version: u8, flags: u32, body: &[u8]) -> Vec<u8> {
    let mut data = vec![version];
    data.extend_from_slice(&flags.to_be_bytes()[1..]);
    data.extend_from_slice(body);
    atom(kind, &data)
}

/// The concatenation of big-endian fields.
pub(crate) fn be(fields: &[&[u8]]) -> Vec<u8> {
    fields.concat()
}
