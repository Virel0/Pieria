//! IVF, the simple container AV1's tools pass raw streams in: a 32-byte file header, then each
//! temporal unit after a 12-byte frame header. Its layout, all numbers little-endian, is
//! checked against ffmpeg and dav1d reading the files back (`docs/decisions/av1-encoder.md`).

/// The file header for `frames` temporal units of `width` × `height` video, at `rate` units
/// per second, each unit `scale` long (frame timestamps count units); none for a side over
/// 65535, which IVF's 16-bit fields can't hold.
pub fn ivf_header(width: u32, height: u32, rate: u32, scale: u32, frames: u32) -> Option<[u8; 32]> {
    let (width, height) = (u16::try_from(width).ok()?, u16::try_from(height).ok()?);
    let mut h = [0u8; 32];
    let fields: [(usize, &[u8]); 8] = [
        (0, b"DKIF"),
        (4, &0u16.to_le_bytes()),
        (6, &32u16.to_le_bytes()),
        (8, b"AV01"),
        (12, &width.to_le_bytes()),
        (14, &height.to_le_bytes()),
        (16, &rate.to_le_bytes()),
        (20, &scale.to_le_bytes()),
    ];
    for (at, bytes) in fields {
        if let Some(dst) = h.get_mut(at..at + bytes.len()) {
            dst.copy_from_slice(bytes);
        }
    }
    if let Some(dst) = h.get_mut(24..28) {
        dst.copy_from_slice(&frames.to_le_bytes());
    }
    Some(h)
}

/// The frame header of a temporal unit of `size` bytes at `timestamp`.
pub fn ivf_frame_header(size: u32, timestamp: u64) -> [u8; 12] {
    let mut h = [0u8; 12];
    let (a, b) = h.split_at_mut(4);
    a.copy_from_slice(&size.to_le_bytes());
    b.copy_from_slice(&timestamp.to_le_bytes());
    h
}
