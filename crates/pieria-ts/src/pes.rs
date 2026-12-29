//! The start of a PES packet (ITU-T H.222.0, table 2-21): its presentation and decode times.

/// The stream IDs whose PES packets carry no header with timestamps (table 2-21's exceptions,
/// numbered in table 2-22): program stream map, padding, private stream 2, ECM, EMM, DSM-CC,
/// H.222.1 type E, and the program stream directory.
const NO_HEADER: [u8; 8] = [0xBC, 0xBE, 0xBF, 0xF0, 0xF1, 0xF2, 0xF8, 0xFF];

/// The presentation and decode times of the PES packet starting `payload`, in 90 kHz ticks;
/// None where the packet carries none, or isn't a PES packet at all.
pub(crate) fn timestamps(payload: &[u8]) -> (Option<u64>, Option<u64>) {
    let Some([0, 0, 1, stream_id, _, _, _, flags, _]) = payload.first_chunk::<9>().copied() else {
        return (None, None);
    };
    if NO_HEADER.contains(&stream_id) {
        return (None, None);
    }
    match flags >> 6 {
        0b10 => (time_at(payload, 9), None),
        0b11 => (time_at(payload, 9), time_at(payload, 14)),
        _ => (None, None),
    }
}

/// The time in the five bytes of `data` from `at` on.
pub(crate) fn time_at(data: &[u8], at: usize) -> Option<u64> {
    Some(time(*data.get(at..)?.first_chunk::<5>()?))
}

/// Where the elementary stream's data starts in the PES packet starting `payload`, and the
/// packet's declared length after its 6-byte start (0 when unbounded, as video's often is);
/// None if `payload` doesn't start a PES packet.
pub(crate) fn data_start(payload: &[u8]) -> Option<(usize, usize)> {
    let [0, 0, 1, stream_id, l0, l1] = payload.first_chunk::<6>().copied()? else {
        return None;
    };
    let length = usize::from(u16::from_be_bytes([l0, l1]));
    if NO_HEADER.contains(&stream_id) {
        return Some((6, length));
    }
    let header = usize::from(*payload.get(8)?);
    Some((9 + header, length))
}

/// A 33-bit time split around marker bits: 3 bits, 15 bits, 15 bits.
fn time([b0, b1, b2, b3, b4]: [u8; 5]) -> u64 {
    (u64::from((b0 >> 1) & 0x07) << 30)
        | (u64::from(b1) << 22)
        | (u64::from(b2 >> 1) << 15)
        | (u64::from(b3) << 7)
        | u64::from(b4 >> 1)
}

#[cfg(test)]
mod tests;
