//! PGS segments as they come in a container: a type byte, a 16-bit size and that many bytes
//! (the `PG` magic and times of a `.sup` file are the container's job), and what each holds.

use pieria_core::Error;

/// The segment types read; window definitions (0x17) are passed over.
pub(super) const PALETTE: u8 = 0x14;
pub(super) const OBJECT: u8 = 0x15;
pub(super) const COMPOSITION: u8 = 0x16;
pub(super) const END: u8 = 0x80;

/// The segments in `data`, as their type, their body and where they start, stopping at one
/// that runs past the end.
pub(super) fn split(data: &[u8]) -> impl Iterator<Item = Result<(u8, &[u8], u64), Error>> {
    let mut rest = data;
    let mut at = 0_u64;
    std::iter::from_fn(move || {
        let [kind, s0, s1] = *rest.first_chunk::<3>()?;
        let size = usize::from(u16::from_be_bytes([s0, s1]));
        let Some(body) = rest.get(3..3 + size) else {
            rest = &[];
            return Some(Err(Error::Truncated { at }));
        };
        let segment = (kind, body, at);
        rest = rest.get(3 + size..).unwrap_or_default();
        at = at.saturating_add(3 + u64::try_from(size).unwrap_or(0));
        Some(Ok(segment))
    })
}

/// How a display set relates to the ones before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum State {
    /// A display update: objects, windows and palettes of the epoch so far stay.
    Normal,
    /// A display refresh: everything needed is sent again, so a player can start here.
    AcquisitionPoint,
    /// A new display: the epoch starts again, with nothing kept from before.
    EpochStart,
}

/// A presentation composition: what a display set shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Composition {
    pub width: u16,
    pub height: u16,
    pub state: State,
    /// Whether only the palette changes.
    pub palette_update: bool,
    pub palette: u8,
    pub objects: Vec<Placed>,
}

/// An object placed on the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Placed {
    pub object: u16,
    pub x: u16,
    pub y: u16,
    pub forced: bool,
    /// The part of the object shown, in the object's own coordinates: left, top, width,
    /// height.
    pub crop: Option<[u16; 4]>,
}

fn u16_at(data: &[u8], i: usize) -> Option<u16> {
    let [a, b] = *data.get(i..)?.first_chunk::<2>()?;
    Some(u16::from_be_bytes([a, b]))
}

/// A presentation composition segment: the video's size, a frame rate byte (not needed), the
/// composition number (not needed), its state, the palette update flag and palette, then each
/// object's ID, window, flags (0x80 cropped, 0x40 forced), position and, when cropped, the
/// cropping rectangle.
pub(super) fn composition(body: &[u8], at: u64) -> Result<Composition, Error> {
    let short = Error::Truncated { at };
    let [
        w0,
        w1,
        h0,
        h1,
        _rate,
        _n0,
        _n1,
        state,
        update,
        palette,
        count,
    ] = *body.first_chunk::<11>().ok_or(short.clone())?;
    let state = match state & 0xC0 {
        0x00 => State::Normal,
        0x40 => State::AcquisitionPoint,
        _ => State::EpochStart,
    };
    let mut objects = Vec::with_capacity(usize::from(count));
    let mut i = 11;
    for _ in 0..count {
        let [_, _, _window, flags] = *body
            .get(i..)
            .and_then(<[u8]>::first_chunk::<4>)
            .ok_or(short.clone())?;
        let field = |k: usize| u16_at(body, i + k).ok_or(short.clone());
        let cropped = flags & 0x80 != 0;
        objects.push(Placed {
            object: field(0)?,
            x: field(4)?,
            y: field(6)?,
            forced: flags & 0x40 != 0,
            crop: if cropped {
                Some([field(8)?, field(10)?, field(12)?, field(14)?])
            } else {
                None
            },
        });
        i += if cropped { 16 } else { 8 };
    }
    Ok(Composition {
        width: u16::from_be_bytes([w0, w1]),
        height: u16::from_be_bytes([h0, h1]),
        state,
        palette_update: update & 0x80 != 0,
        palette,
        objects,
    })
}

/// A palette definition segment: the palette's ID, its version (not needed), then entries of
/// index, Y, Cr, Cb and alpha.
pub(super) fn palette(body: &[u8], at: u64) -> Result<(u8, &[[u8; 5]]), Error> {
    let [id, _version] = *body.first_chunk::<2>().ok_or(Error::Truncated { at })?;
    let (entries, _) = body.get(2..).unwrap_or_default().as_chunks::<5>();
    Ok((id, entries))
}

/// A piece of an object definition: the object's ID, version (not needed), whether this is its
/// first and last piece, and its data; a first piece also gives the object data's length (its
/// width, height and run-length data) before that data.
pub(super) struct Piece<'a> {
    pub object: u16,
    pub first: Option<u32>,
    pub last: bool,
    pub data: &'a [u8],
}

pub(super) fn piece(body: &[u8], at: u64) -> Result<Piece<'_>, Error> {
    let short = Error::Truncated { at };
    let [o0, o1, _version, flags] = *body.first_chunk::<4>().ok_or(short.clone())?;
    let first = flags & 0x80 != 0;
    let (length, data) = if first {
        let [l0, l1, l2] = *body
            .get(4..)
            .and_then(<[u8]>::first_chunk::<3>)
            .ok_or(short)?;
        (
            Some(u32::from_be_bytes([0, l0, l1, l2])),
            body.get(7..).unwrap_or_default(),
        )
    } else {
        (None, body.get(4..).unwrap_or_default())
    };
    Ok(Piece {
        object: u16::from_be_bytes([o0, o1]),
        first: length,
        last: flags & 0x40 != 0,
        data,
    })
}
