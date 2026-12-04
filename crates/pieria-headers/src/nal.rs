//! NAL units, as H.264 and H.265 both define them: split out of an Annex B byte stream by their
//! start codes, and with the emulation prevention bytes taken out of their payload (H.264
//! clause 7.3.1, H.265 clause 7.3.1.1).

/// The NAL units in an Annex B byte stream (H.264 annex B, H.265 annex B): each starts after a
/// `00 00 01` start code and runs to the next, less the zero bytes before that one. Emulation
/// prevention keeps `00 00 01` out of the units themselves, so every one found is a start code.
pub fn annex_b(data: &[u8]) -> Vec<&[u8]> {
    let starts: Vec<usize> = data
        .windows(3)
        .enumerate()
        .filter(|(_, w)| *w == [0, 0, 1])
        .map(|(i, _)| i + 3)
        .collect();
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

#[cfg(test)]
mod tests;
