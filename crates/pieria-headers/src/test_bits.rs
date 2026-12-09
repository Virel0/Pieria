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

/// An unsigned exp-Golomb field, `ue(v)`, for [`pack`]: values up to 2^31.
pub(crate) fn ue(value: u64) -> (u64, u32) {
    let code = value + 1;
    let bits = u64::BITS - code.leading_zeros();
    (code, 2 * bits - 1)
}

/// A signed exp-Golomb field, `se(v)`, for [`pack`].
pub(crate) fn se(value: i64) -> (u64, u32) {
    let magnitude = value.unsigned_abs();
    ue(if value > 0 {
        2 * magnitude - 1
    } else {
        2 * magnitude
    })
}

/// A NAL unit with header byte `header` whose RBSP is `fields` then the stop bit, with
/// emulation prevention bytes put in.
pub(crate) fn nal(header: u8, fields: &[(u64, u32)]) -> Vec<u8> {
    let mut all = fields.to_vec();
    all.push((1, 1));
    let mut unit = vec![header];
    unit.extend(crate::nal::emulation_prevented(&pack(&all)));
    unit
}
