//! Ogg pages (RFC 3533, 6): a 27-byte header with the capture pattern `OggS`, then a segment
//! table of lacing values, then the segments themselves, checked by a CRC over the whole page.

use pieria_bits::crc32_ogg;
use pieria_core::Error;

/// The capture pattern every page starts with.
pub const CAPTURE: [u8; 4] = *b"OggS";
/// The length of a page header before its segment table.
pub const HEADER_LEN: usize = 27;
/// The longest a page can be: a header, 255 lacing values and 255 segments of 255 bytes.
pub const MAX_PAGE_LEN: usize = HEADER_LEN + 255 + 255 * 255;

/// Where a page's CRC sits in its header.
const CRC_AT: usize = 22;

/// One page, borrowed from the bytes it was read from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Page<'a> {
    /// Whether its first segment continues a packet from the stream's page before.
    pub continued: bool,
    /// Whether it's its logical stream's first page (beginning of stream).
    pub first: bool,
    /// Whether it's its logical stream's last page (end of stream).
    pub last: bool,
    /// Its granule position, which the codec defines (a sample count for audio), as of the last
    /// packet that ends on the page; `None` (all ones in the file) when no packet ends on it.
    pub granule: Option<u64>,
    /// The serial number of its logical stream.
    pub serial: u32,
    /// Its place in its logical stream, counting from the stream's first page.
    pub sequence: u32,
    /// Its lacing values: each segment's length, where a value below 255 ends a packet.
    pub lacing: &'a [u8],
    /// Its segments, one after another.
    pub body: &'a [u8],
}

impl Page<'_> {
    /// How many bytes the whole page takes.
    pub fn len(&self) -> usize {
        HEADER_LEN + self.lacing.len() + self.body.len()
    }

    /// Whether the page carries no segments.
    pub fn is_empty(&self) -> bool {
        self.lacing.is_empty()
    }

    /// How many packets end on the page.
    pub fn packets_ending(&self) -> usize {
        self.lacing.iter().filter(|&&l| l < 255).count()
    }
}

/// The length of the page `data` starts with, from its header and segment table, before its
/// CRC is checked: [`Error::Truncated`] if `data` ends before the header or segment table does,
/// an error if it doesn't start with the capture pattern or is of a version other than 0.
pub fn page_len(data: &[u8]) -> Result<usize, Error> {
    let header = data.first_chunk::<HEADER_LEN>().ok_or(truncated(data))?;
    if header.first_chunk::<4>() != Some(&CAPTURE) {
        return Err(Error::Invalid {
            at: 0,
            what: "an Ogg page without its capture pattern",
        });
    }
    if header.get(4) != Some(&0) {
        return Err(Error::Unsupported {
            at: 4,
            what: "an Ogg page of a version other than 0",
        });
    }
    let segments = usize::from(header.get(26).copied().unwrap_or(0));
    let lacing = data
        .get(HEADER_LEN..HEADER_LEN + segments)
        .ok_or(truncated(data))?;
    let body: usize = lacing.iter().map(|&l| usize::from(l)).sum();
    Ok(HEADER_LEN + segments + body)
}

/// Reads the page `data` starts with and checks its CRC. `data` may go on past the page;
/// [`Page::len`] says where it ends.
pub fn parse_page(data: &[u8]) -> Result<Page<'_>, Error> {
    let len = page_len(data)?;
    let page = data.get(..len).ok_or(truncated(data))?;
    if !crc_matches(page) {
        return Err(Error::Invalid {
            at: CRC_AT as u64,
            what: "an Ogg page whose CRC doesn't match",
        });
    }
    Ok(fields(page))
}

/// Whether the CRC stored in `page`, a whole page, matches its bytes.
pub(crate) fn crc_matches(page: &[u8]) -> bool {
    let crc = crc32_ogg(0, page.get(..CRC_AT).unwrap_or_default());
    let crc = crc32_ogg(crc, &[0; 4]);
    let crc = crc32_ogg(crc, page.get(CRC_AT + 4..).unwrap_or_default());
    crc == u32::from_le_bytes(field(page, CRC_AT))
}

/// The fields of `page`, a whole page whose length [`page_len`] gave.
pub(crate) fn fields(page: &[u8]) -> Page<'_> {
    let flags = page.get(5).copied().unwrap_or(0);
    let granule = u64::from_le_bytes(
        page.get(6..14)
            .and_then(|b| b.first_chunk::<8>())
            .copied()
            .unwrap_or_default(),
    );
    let segments = usize::from(page.get(26).copied().unwrap_or(0));
    Page {
        continued: flags & 1 != 0,
        first: flags & 2 != 0,
        last: flags & 4 != 0,
        granule: (granule != u64::MAX).then_some(granule),
        serial: u32::from_le_bytes(field(page, 14)),
        sequence: u32::from_le_bytes(field(page, 18)),
        lacing: page
            .get(HEADER_LEN..HEADER_LEN + segments)
            .unwrap_or_default(),
        body: page.get(HEADER_LEN + segments..).unwrap_or_default(),
    }
}

/// The four bytes of `page` at `at`.
fn field(page: &[u8], at: usize) -> [u8; 4] {
    page.get(at..)
        .and_then(|b| b.first_chunk::<4>())
        .copied()
        .unwrap_or_default()
}

/// Writes a page around `lacing` and `body`, CRC included: for tests and tools that make Ogg.
/// `flags` holds the continued (1), first (2) and last (4) bits.
pub fn write_page(
    flags: u8,
    granule: Option<u64>,
    serial: u32,
    sequence: u32,
    lacing: &[u8],
    body: &[u8],
) -> Vec<u8> {
    let mut page = Vec::with_capacity(HEADER_LEN + lacing.len() + body.len());
    page.extend_from_slice(&CAPTURE);
    page.extend_from_slice(&[0, flags]);
    page.extend_from_slice(&granule.unwrap_or(u64::MAX).to_le_bytes());
    page.extend_from_slice(&serial.to_le_bytes());
    page.extend_from_slice(&sequence.to_le_bytes());
    page.extend_from_slice(&[0; 4]);
    page.push(u8::try_from(lacing.len()).unwrap_or(u8::MAX));
    page.extend_from_slice(lacing);
    page.extend_from_slice(body);
    let crc = crc32_ogg(0, &page);
    if let Some(field) = page.get_mut(CRC_AT..CRC_AT + 4) {
        field.copy_from_slice(&crc.to_le_bytes());
    }
    page
}

fn truncated(data: &[u8]) -> Error {
    Error::Truncated {
        at: data.len() as u64,
    }
}

#[cfg(test)]
mod tests;
