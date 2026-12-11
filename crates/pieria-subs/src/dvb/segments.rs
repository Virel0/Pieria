//! DVB subtitling segments (ETSI EN 300 743, 7.2): the generic header, and the display
//! definition, page composition and region composition segments.

use pieria_core::Error;

/// The segment types read (table 7); the rest are passed over, as 7.2.0.1 asks.
pub(super) const PAGE: u8 = 0x10;
pub(super) const REGION: u8 = 0x11;
pub(super) const CLUT: u8 = 0x12;
pub(super) const OBJECT: u8 = 0x13;
pub(super) const DISPLAY: u8 = 0x14;
pub(super) const END: u8 = 0x80;

/// A segment: its type, page and body, and where it starts.
pub(super) struct Segment<'a> {
    pub kind: u8,
    pub page: u16,
    pub body: &'a [u8],
    pub at: u64,
}

/// The segments of a PES data field (table 3) or of a Matroska block: an optional data
/// identifier (0x20) and stream ID (0x00), then segments each starting with the sync byte 0x0F,
/// until anything else (the end marker 0xFF).
pub(super) fn split(data: &[u8]) -> impl Iterator<Item = Result<Segment<'_>, Error>> {
    let start = if data.starts_with(&[0x20, 0x00]) {
        2
    } else {
        0
    };
    let mut rest = data.get(start..).unwrap_or_default();
    let mut at = start as u64;
    std::iter::from_fn(move || {
        let [0x0F, kind, p0, p1, l0, l1] = *rest.first_chunk::<6>()? else {
            return None;
        };
        let length = usize::from(u16::from_be_bytes([l0, l1]));
        let Some(body) = rest.get(6..6 + length) else {
            rest = &[];
            return Some(Err(Error::Truncated { at }));
        };
        let segment = Segment {
            kind,
            page: u16::from_be_bytes([p0, p1]),
            body,
            at,
        };
        rest = rest.get(6 + length..).unwrap_or_default();
        at = at.saturating_add(6 + length as u64);
        Some(Ok(segment))
    })
}

/// The display the subtitles are placed on (7.2.1): its size, and the window inside it they're
/// drawn in, as left and top offsets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Display {
    pub width: u32,
    pub height: u32,
    pub x: u32,
    pub y: u32,
}

impl Default for Display {
    /// 720 × 576, which a stream without a display definition assumes (5.1.3).
    fn default() -> Self {
        Self {
            width: 720,
            height: 576,
            x: 0,
            y: 0,
        }
    }
}

fn u16_at(body: &[u8], i: usize) -> Option<u16> {
    let [a, b] = *body.get(i..)?.first_chunk::<2>()?;
    Some(u16::from_be_bytes([a, b]))
}

/// A display definition segment: a version and window flag, the width and height less one,
/// and with the flag, the window's left, right, top and bottom.
pub(super) fn display(body: &[u8], at: u64) -> Result<Display, Error> {
    let short = || Error::Truncated { at };
    let flags = *body.first().ok_or_else(short)?;
    let field = |i| u16_at(body, i).map(u32::from).ok_or_else(short);
    let (x, y) = if flags & 0x08 != 0 {
        (field(5)?, field(9)?)
    } else {
        (0, 0)
    };
    Ok(Display {
        width: field(1)? + 1,
        height: field(3)? + 1,
        x,
        y,
    })
}

/// The page states (table 10).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum State {
    /// A page update: only what changed comes.
    Normal,
    /// A page refresh: everything comes again.
    AcquisitionPoint,
    /// A new page: an epoch starts, and everything before is dropped.
    ModeChange,
}

/// A page composition: its time-out in seconds, state, and the regions shown with their
/// positions.
pub(super) struct Page {
    pub time_out: u8,
    pub state: State,
    pub regions: Vec<(u8, u32, u32)>,
}

/// A page composition segment (7.2.2): the time-out, version and state, then six bytes a
/// region: its ID, a reserved byte, and its position.
pub(super) fn page(body: &[u8], at: u64) -> Result<Page, Error> {
    let [time_out, flags] = *body.first_chunk::<2>().ok_or(Error::Truncated { at })?;
    let state = match (flags >> 2) & 3 {
        0 => State::Normal,
        1 => State::AcquisitionPoint,
        _ => State::ModeChange,
    };
    let (entries, _) = body.get(2..).unwrap_or_default().as_chunks::<6>();
    let regions = entries
        .iter()
        .map(|&[id, _, x0, x1, y0, y1]| {
            (
                id,
                u32::from(u16::from_be_bytes([x0, x1])),
                u32::from(u16::from_be_bytes([y0, y1])),
            )
        })
        .collect();
    Ok(Page {
        time_out,
        state,
        regions,
    })
}

/// A region composition: its ID, whether to fill it, size, pixel depth in bits (2, 4 or 8;
/// reserved values read as 8), CLUT family, background codes for each depth, and the objects
/// it shows with their positions in it.
pub(super) struct RegionSetup {
    pub id: u8,
    pub fill: bool,
    pub width: u16,
    pub height: u16,
    pub depth: u8,
    pub clut: u8,
    /// The background as an 8-, 4- and 2-bit code.
    pub background: [u8; 3],
    pub objects: Vec<(u16, u32, u32)>,
}

/// A region composition segment (7.2.3). Objects of a type other than a bitmap (characters)
/// are listed too, and simply never drawn.
pub(super) fn region(body: &[u8], at: u64) -> Result<RegionSetup, Error> {
    let short = || Error::Truncated { at };
    let [id, flags, w0, w1, h0, h1, depth, clut, code8, code42] =
        *body.first_chunk::<10>().ok_or_else(short)?;
    let mut objects = Vec::new();
    let mut i = 10;
    while let Some(&[o0, o1, p0, p1, v0, v1]) = body.get(i..).and_then(<[u8]>::first_chunk::<6>) {
        let kind = p0 >> 6;
        objects.push((
            u16::from_be_bytes([o0, o1]),
            u32::from(u16::from_be_bytes([p0 & 0x0F, p1])),
            u32::from(u16::from_be_bytes([v0 & 0x0F, v1])),
        ));
        // Character objects carry foreground and background codes after the positions.
        i += if kind == 1 || kind == 2 { 8 } else { 6 };
    }
    Ok(RegionSetup {
        id,
        fill: flags & 0x08 != 0,
        width: u16::from_be_bytes([w0, w1]),
        height: u16::from_be_bytes([h0, h1]),
        depth: match (depth >> 2) & 7 {
            1 => 2,
            2 => 4,
            _ => 8,
        },
        clut,
        background: [code8, code42 >> 4, (code42 >> 2) & 3],
        objects,
    })
}
