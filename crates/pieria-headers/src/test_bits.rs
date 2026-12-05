//! Builds bit strings for the unit tests, field by field.

/// Packs (value, width) fields most significant bit first, padding the last byte with zeros.
pub(crate) fn pack(fields: &[(u64, u32)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut used = 0u32;
    for &(value, width) in fields {
        for i in (0..width).rev() {
            if used.is_multiple_of(8) {
                out.push(0);
            }
            if let Some(last) = out.last_mut() {
                *last |= u8::from((value >> i) & 1 == 1) << (7 - used % 8);
            }
            used += 1;
        }
    }
    out
}
