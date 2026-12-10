//! NAL units, as H.264 and H.265 both define them: split out of an Annex B byte stream by their
//! start codes, or out of a sample whose units each follow their length (as MP4 and Matroska
//! store them, the length's size given by the configuration record, [`crate::config`]), and with
//! the emulation prevention bytes taken out of their payload (H.264 clause 7.3.1, H.265 clause
//! 7.3.1.1).

use pieria_core::Error;

/// The NAL units in an Annex B byte stream (H.264 annex B, H.265 annex B): each starts after a
/// `00 00 01` start code and runs to the next, less the zero bytes before that one. Emulation
/// prevention keeps `00 00 01` out of the units themselves, so every one found is a start code.
pub fn annex_b(data: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    // At byte i, which would end a start code: a byte above 1 can't be in one, so the next
    // can end no sooner than three bytes on. Copying large frames spends its time here.
    let mut i = 2;
    while let Some(&b) = data.get(i) {
        if b > 1 {
            i += 3;
            continue;
        }
        if b == 1 && data.get(i - 2..i) == Some(&[0, 0][..]) {
            starts.push(i + 1);
            i += 3;
            continue;
        }
        i += 1;
    }
    let mut units = Vec::with_capacity(starts.len());
    for (k, &start) in starts.iter().enumerate() {
        let end = starts.get(k + 1).map_or(data.len(), |next| next - 3);
        let unit = data.get(start..end).unwrap_or(&[]);
        let zeros = unit.iter().rev().take_while(|&&b| b == 0).count();
        if let Some(unit) = unit.get(..unit.len() - zeros).filter(|u| !u.is_empty()) {
            units.push(unit);
        }
    }
    units
}

/// The NAL units of a sample in which each follows its length, a big-endian number of
/// `length_size` bytes (1 to 4). A length running past the end of the sample is refused, and so
/// is a length of zero, as it gives no unit.
pub fn length_prefixed(data: &[u8], length_size: u8) -> Result<Vec<&[u8]>, Error> {
    if !(1..=4).contains(&length_size) {
        return Err(crate::invalid(
            "a NAL unit length size other than 1 to 4 bytes",
        ));
    }
    let size = usize::from(length_size);
    let mut units = Vec::new();
    let mut rest = data;
    while !rest.is_empty() {
        let at = u64::try_from(data.len() - rest.len()).unwrap_or(u64::MAX);
        let (head, tail) = rest.split_at_checked(size).ok_or(Error::Truncated { at })?;
        let length = head.iter().fold(0usize, |n, &b| (n << 8) | usize::from(b));
        if length == 0 {
            return Err(Error::Invalid {
                at,
                what: "a NAL unit length of zero",
            });
        }
        let (unit, after) = tail
            .split_at_checked(length)
            .ok_or(Error::Truncated { at })?;
        units.push(unit);
        rest = after;
    }
    Ok(units)
}

/// `payload` with its emulation prevention bytes taken out: the `03` in each `00 00 03`.
pub fn rbsp(payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len());
    let mut zeros = 0;
    for &byte in payload {
        if zeros >= 2 && byte == 0x03 {
            zeros = 0;
            continue;
        }
        zeros = if byte == 0 { zeros + 1 } else { 0 };
        out.push(byte);
    }
    out
}

/// How many bytes of `payload` hold its RBSP's first `rbsp_bytes` bytes, with the emulation
/// prevention bytes among them: where the byte after them starts in the payload as stored. An
/// emulation prevention byte right after them is counted too, as it isn't part of what follows.
pub fn escaped_length(payload: &[u8], rbsp_bytes: u64) -> u64 {
    let mut kept = 0u64;
    let mut zeros = 0;
    for (i, &byte) in payload.iter().enumerate() {
        let emulation = zeros >= 2 && byte == 0x03;
        if kept == rbsp_bytes && !emulation {
            return u64::try_from(i).unwrap_or(u64::MAX);
        }
        if emulation {
            zeros = 0;
            continue;
        }
        zeros = if byte == 0 { zeros + 1 } else { 0 };
        kept += 1;
    }
    u64::try_from(payload.len()).unwrap_or(u64::MAX)
}

/// `rbsp` with emulation prevention bytes put in, as a NAL unit's payload carries it: a `03`
/// after every two zero bytes that a byte of `00` to `03` follows, and after two zero bytes that
/// end the payload (H.265 clause 7.4.2).
pub fn emulation_prevented(rbsp: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(rbsp.len() + rbsp.len() / 64 + 1);
    let mut zeros = 0;
    for &byte in rbsp {
        if zeros >= 2 && byte <= 0x03 {
            out.push(0x03);
            zeros = 0;
        }
        zeros = if byte == 0 { zeros + 1 } else { 0 };
        out.push(byte);
    }
    if zeros >= 2 {
        out.push(0x03);
    }
    out
}

#[cfg(test)]
mod tests;
