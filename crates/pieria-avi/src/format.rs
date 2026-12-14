//! What a stream's format chunk (`strf`) holds: a `BITMAPINFOHEADER` for video and a
//! `WAVEFORMATEX` (or `WAVEFORMATEXTENSIBLE`) for audio, as Microsoft's documentation of those
//! structures describes them, each followed by the codec's own setup data.

use pieria_core::Error;

use crate::fields::Fields;
use crate::riff::FourCc;

/// A video stream's format: `BITMAPINFOHEADER`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BitmapInfo {
    /// `biWidth`, in pixels.
    pub width: i32,
    /// `biHeight`, in pixels: below zero for uncompressed pictures stored top row first.
    pub height: i32,
    /// `biBitCount`, bits per pixel.
    pub bit_count: u16,
    /// `biCompression`, the codec's four-character code.
    pub compression: FourCc,
    /// `biSizeImage`, in bytes.
    pub size_image: u32,
    /// What follows the 40-byte structure: a codec's setup data (such as H.264's parameter
    /// sets) or a palette.
    pub extra: Vec<u8>,
}

/// An audio stream's format: `WAVEFORMATEX`, or the `WAVEFORMAT` it extends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaveFormat {
    /// `wFormatTag`: 1 PCM, 3 IEEE float, 0xFFFE extensible, or a codec's registered tag. For
    /// `WAVEFORMATEXTENSIBLE`, the tag its sub-format stands for (see [`WaveFormat::extensible`]).
    pub format_tag: u16,
    /// `nChannels`.
    pub channels: u16,
    /// `nSamplesPerSec`.
    pub samples_per_sec: u32,
    /// `nAvgBytesPerSec`.
    pub avg_bytes_per_sec: u32,
    /// `nBlockAlign`, the bytes of the smallest unit of the data.
    pub block_align: u16,
    /// `wBitsPerSample`, or 0 where the structure is too short to have it.
    pub bits_per_sample: u16,
    /// `WAVEFORMATEXTENSIBLE`'s fields, where the tag is 0xFFFE and its sub-format is one of the
    /// registered tags turned into a GUID.
    pub extensible: Option<Extensible>,
    /// The `cbSize` bytes after the structure (after `WAVEFORMATEXTENSIBLE`'s for that format):
    /// a codec's setup data, such as AAC's AudioSpecificConfig.
    pub extra: Vec<u8>,
}

/// `WAVEFORMATEXTENSIBLE`'s own fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Extensible {
    /// `wValidBitsPerSample`.
    pub valid_bits: u16,
    /// `dwChannelMask`, the speakers the channels feed.
    pub channel_mask: u32,
}

/// The tag of `WAVEFORMATEXTENSIBLE`.
const EXTENSIBLE: u16 = 0xFFFE;

/// A sub-format GUID after its first two bytes, the format tag, as written in the file
/// (`XXXXXXXX-0000-0010-8000-00AA00389B71`, its first three fields little-endian).
const GUID_TAIL: [u8; 14] = [0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xAA, 0, 0x38, 0x9B, 0x71];

/// Reads a `BITMAPINFOHEADER` from a format chunk's data, which starts at byte `at`, or from
/// elsewhere the structure is stored, such as Matroska's `V_MS/VFW/FOURCC` setup data.
pub fn bitmap_info(data: &[u8], at: u64) -> Result<BitmapInfo, Error> {
    let mut f = Fields::new(data, at);
    let _size = f.u32()?;
    let width = f.i32()?;
    let height = f.i32()?;
    let _planes = f.u16()?;
    let bit_count = f.u16()?;
    let compression = f.array()?;
    let size_image = f.u32()?;
    // Pixels per metre, colours used and colours important.
    f.take(16)?;
    Ok(BitmapInfo {
        width,
        height,
        bit_count,
        compression,
        size_image,
        extra: f.rest().to_vec(),
    })
}

/// Reads a `WAVEFORMATEX` from a format chunk's data, which starts at byte `at`: 14 bytes at
/// least (`WAVEFORMAT`), with `wBitsPerSample` and `cbSize` where the chunk is long enough.
pub(crate) fn wave_format(data: &[u8], at: u64) -> Result<WaveFormat, Error> {
    let mut f = Fields::new(data, at);
    let mut format_tag = f.u16()?;
    let channels = f.u16()?;
    let samples_per_sec = f.u32()?;
    let avg_bytes_per_sec = f.u32()?;
    let block_align = f.u16()?;
    let bits_per_sample = if f.is_empty() { 0 } else { f.u16()? };
    let extra_size = if f.is_empty() { 0 } else { f.u16()? };
    // Writers that leave cbSize short or long: what's there is the setup data.
    let mut extra = f.rest();
    extra = extra.get(..usize::from(extra_size)).unwrap_or(extra);
    let mut extensible = None;
    if format_tag == EXTENSIBLE {
        let mut e = Fields::new(extra, at.saturating_add(18));
        if let (Ok(valid_bits), Ok(channel_mask), Ok(tag), Ok(tail)) =
            (e.u16(), e.u32(), e.u16(), e.array::<14>())
            && tail == GUID_TAIL
        {
            format_tag = tag;
            extensible = Some(Extensible {
                valid_bits,
                channel_mask,
            });
            extra = e.rest();
        }
    }
    Ok(WaveFormat {
        format_tag,
        channels,
        samples_per_sec,
        avg_bytes_per_sec,
        block_align,
        bits_per_sample,
        extensible,
        extra: extra.to_vec(),
    })
}
