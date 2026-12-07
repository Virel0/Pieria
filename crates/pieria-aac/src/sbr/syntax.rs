//! Reading SBR's data from a fill element, as `docs/observations/aac-sbr.md` and
//! `docs/observations/aac-sbr-syntax.md` observed its layout: an optional header, then one
//! channel's data or a channel pair's, coupled or not. The values are kept as coded; what
//! they mean across frames is the decoder's.

use pieria_core::Error;

use super::{AdjustSettings, BandSettings, Bands, Patches};
use crate::bits::Bits;

mod values;

use values::{NOISE, NOISE_BALANCE, noise_bands, read_envelopes, read_noise};

/// The most envelopes a frame takes: ffmpeg refuses more.
pub const MAX_ENVELOPES: usize = 5;
/// The most bands a table can hold.
pub const MAX_BANDS: usize = 64;
/// The fill element's extension type for SBR data, and for SBR data after a 10-bit check
/// value ffmpeg doesn't check.
pub const EXTENSIONS: [u8; 2] = [13, 14];
/// The most bytes a fill element holds: a count of 15 and 255 more, less one.
pub const MAX_FILL: usize = 269;
/// The bits of the check value extension type 14 starts with.
const CHECK_BITS: usize = 10;
/// The most noise bands a header may set up: ffmpeg refuses more.
pub(super) const MAX_NOISE_BANDS: usize = 5;

/// What an SBR header sets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    /// Envelopes in 3 dB steps; else 1.5 dB steps.
    pub three_db: bool,
    /// The fields that set the bands. A header without its first extra fields takes
    /// frequency scale 2, alter scale on and noise bands 2.
    pub bands: BandSettings,
    /// The fields that set the gains. A header without its second extra fields takes
    /// limiter bands 2, limiter gains 2, interpolation on and smoothing off.
    pub adjust: AdjustSettings,
}

/// A header and the bands it sets up at the stream's core rate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Setup {
    /// The header.
    pub header: Header,
    /// Its bands.
    pub bands: Bands,
}

impl Setup {
    /// The setup `header` makes at core sample rate index `rate`. Refused, as ffmpeg refuses
    /// the header: bands [`Bands`] refuses, a range of more copies than [`Patches`] takes, and
    /// more than five noise bands.
    pub fn new(rate: usize, header: Header) -> Result<Self, Error> {
        let bands = Bands::new(rate, &header.bands)?;
        Patches::new(rate, &bands)?;
        if bands.noise().len() > MAX_NOISE_BANDS + 1 {
            return Err(Error::Invalid {
                at: 0,
                what: "an SBR header of more noise bands than ffmpeg takes",
            });
        }
        Ok(Self { header, bands })
    }
}

/// A frame's time grid, its fields as coded (`aac-sbr-syntax.md`, "Time grids").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Grid {
    /// The frame class, 0 to 3.
    pub class: u8,
    /// Envelopes, 1 to [`MAX_ENVELOPES`].
    pub envelopes: usize,
    /// The 2-bit field after the class in classes 2 and 3 (the first of two in class 3).
    pub start: u8,
    /// The 2-bit field after the class in class 1, the second in class 3.
    pub end: u8,
    /// How many of `steps` class 3 reads with its first count; all of them in class 2.
    pub from_start: usize,
    /// The 2-bit fields after the counts, in order.
    pub steps: [u8; MAX_ENVELOPES - 1],
    /// How many `steps` there are.
    pub step_count: usize,
    /// The pointer, as wide as the bits that write the envelope count.
    pub pointer: u8,
    /// Each envelope's frequency resolution, first envelope first: high or low.
    pub high_resolution: [bool; MAX_ENVELOPES],
}

impl Grid {
    /// Noise envelopes: one for one envelope, else two.
    pub fn noise_envelopes(&self) -> usize {
        if self.envelopes == 1 { 1 } else { 2 }
    }
}

/// One channel's data, values as coded: across frequency, the first band's raw value then
/// each band's step from the band below; across time, each band's step from the envelope
/// before.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Channel {
    /// The time grid.
    pub grid: Grid,
    /// For each envelope, whether it is coded across time.
    pub envelope_time: [bool; MAX_ENVELOPES],
    /// For each noise envelope, whether it is coded across time.
    pub noise_time: [bool; 2],
    /// Each noise band's inverse filtering mode, 0 to 3.
    pub inverse_filtering: [u8; MAX_BANDS],
    /// The envelopes' values by envelope, then band.
    pub envelopes: [[i8; MAX_BANDS]; MAX_ENVELOPES],
    /// The noise floors' values by noise envelope, then noise band.
    pub noise: [[i8; MAX_BANDS]; 2],
    /// Each high-resolution band's sinusoid flag.
    pub sinusoids: [bool; MAX_BANDS],
    /// Whether any sinusoid flag was sent.
    pub has_sinusoids: bool,
}

impl Default for Channel {
    fn default() -> Self {
        Self {
            grid: Grid::default(),
            envelope_time: [false; MAX_ENVELOPES],
            noise_time: [false; 2],
            inverse_filtering: [0; MAX_BANDS],
            envelopes: [[0; MAX_BANDS]; MAX_ENVELOPES],
            noise: [[0; MAX_BANDS]; 2],
            sinusoids: [false; MAX_BANDS],
            has_sinusoids: false,
        }
    }
}

/// One fill element's SBR data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Payload {
    /// The setup of the header it carried, if any.
    pub setup: Option<Setup>,
    /// Whether a pair's data is coupled.
    pub coupled: bool,
    /// The channels' data: one for a single channel, two for a pair. In a coupled pair the
    /// second channel's envelopes and noise floors are balances, and both share the first's
    /// grid and inverse filtering modes.
    pub channels: [Channel; 2],
    /// How many channels `channels` holds.
    pub count: usize,
    /// Whether extended data was flagged; it is skipped to the fill element's end.
    pub extended: bool,
    /// The bits after the data, or after the extended data flag when it is set, to the
    /// element's end.
    pub left: usize,
}

/// Reads the SBR data of a fill element: `data` from the extension type's 4 bits to the
/// element's last byte. `pair` for the data after a channel pair; `rate` the core sample rate
/// index; `setup` the last header's, which a frame without a header needs, carried from frame
/// to frame as ffmpeg carries it: a header read takes its place, and a refused payload clears
/// it, header and all, so the frames after it are refused until the next header
/// (`aac-sbr-syntax.md`, "After a refused frame"). Extended data is skipped to the end.
/// Refused: data before any header, a header [`Setup::new`] refuses, more envelopes than
/// ffmpeg takes, raw values and noise floor codewords ffmpeg refuses, and data that runs past
/// the element. A fill element of another extension type is refused and leaves `setup` alone.
pub fn read(
    data: &[u8],
    pair: bool,
    rate: usize,
    setup: &mut Option<Setup>,
) -> Result<Payload, Error> {
    let mut bits = Bits::new(data);
    let kind = bits.read(4)?;
    if !EXTENSIONS.iter().any(|&e| kind == u32::from(e)) {
        return Err(bits.invalid("a fill element without SBR data"));
    }
    let payload = read_payload(&mut bits, kind, pair, rate, setup.as_ref(), true);
    match &payload {
        Ok(p) if p.setup.is_some() => *setup = p.setup,
        Ok(_) => {}
        Err(_) => *setup = None,
    }
    payload
}

/// The inverse filtering modes of SBR data that [`read`] refused, if the data reaches them
/// before what it was refused for: ffmpeg keeps them as the modes the next frame's come after
/// (`aac-sbr-invf.md`). `setup` is the one [`read`] was given. The payload holds the header
/// the data carries, if any, and each channel's grid, directions and modes alone.
pub(super) fn read_modes(
    data: &[u8],
    pair: bool,
    rate: usize,
    setup: Option<&Setup>,
) -> Option<Payload> {
    let mut bits = Bits::new(data);
    let kind = bits.read(4).ok()?;
    if !EXTENSIONS.iter().any(|&e| kind == u32::from(e)) {
        return None;
    }
    read_payload(&mut bits, kind, pair, rate, setup, false).ok()
}

/// The extension ID of parametric stereo's data, in a single channel's extended data.
pub(crate) const PARAMETRIC_STEREO: u32 = 2;

/// The extension ID that starts the extended data of `data`, whose [`Payload`] `read` gave
/// `payload`: after the count (4 bits, or 15 and 8 more), 2 bits. Apple's HE-AACv2 frames give
/// 2 there, parametric stereo (`docs/observations/aac-he-signalling.md`). None without extended
/// data, or with a count of 0.
pub(crate) fn extension(data: &[u8], payload: &Payload) -> Option<u32> {
    extended(data, payload).map(|(id, _, _)| id)
}

/// Where parametric stereo's data lies in `data`, whose [`Payload`] `read` gave `payload`:
/// its first bit, after the extension ID, and the bits the count gives it, when the extended
/// data starts with ID 2. ffmpeg reads parametric stereo only there
/// (`docs/observations/aac-ps-syntax.md`).
pub(crate) fn parametric_stereo(data: &[u8], payload: &Payload) -> Option<(usize, usize)> {
    match extended(data, payload) {
        Some((PARAMETRIC_STEREO, start, len)) => Some((start, len)),
        _ => None,
    }
}

/// The extended data's first extension ID, the bit after it, and the bits the count leaves
/// after it.
fn extended(data: &[u8], payload: &Payload) -> Option<(u32, usize, usize)> {
    if !payload.extended {
        return None;
    }
    let mut bits = Bits::new(data);
    bits.skip((8 * data.len()).checked_sub(payload.left)?)
        .ok()?;
    let mut count = bits.read(4).ok()?;
    if count == 15 {
        count += bits.read(8).ok()?;
    }
    if count == 0 {
        return None;
    }
    let id = bits.read(2).ok()?;
    let start = 8 * data.len() - bits.left();
    Some((id, start, 8 * count as usize - 2))
}

/// Reads the SBR data after its extension type `kind`; with `whole` false, only as far as
/// the inverse filtering modes.
fn read_payload(
    bits: &mut Bits<'_>,
    kind: u32,
    pair: bool,
    rate: usize,
    setup: Option<&Setup>,
    whole: bool,
) -> Result<Payload, Error> {
    if kind == u32::from(EXTENSIONS[1]) {
        bits.skip(CHECK_BITS)?;
    }
    let new = if bits.bit()? {
        Some(Setup::new(rate, read_header(bits)?)?)
    } else {
        None
    };
    let current = new
        .as_ref()
        .or(setup)
        .ok_or(bits.invalid("SBR data before an SBR header"))?;
    let mut out = Payload {
        setup: new,
        coupled: false,
        channels: [Channel::default(); 2],
        count: if pair { 2 } else { 1 },
        extended: false,
        left: 0,
    };
    let [first, second] = &mut out.channels;
    if pair {
        if bits.bit()? {
            bits.skip(8)?;
        }
        out.coupled = bits.bit()?;
        if out.coupled {
            read_coupled(bits, current, first, second, whole)?;
        } else {
            read_pair(bits, current, first, second, whole)?;
        }
        if !whole {
            return Ok(out);
        }
    } else {
        if bits.bit()? {
            bits.skip(4)?;
        }
        first.grid = read_grid(bits)?;
        read_directions(bits, first)?;
        read_inverse_filtering(bits, current, first)?;
        if !whole {
            return Ok(out);
        }
        read_envelopes(bits, current, first, false)?;
        read_noise(bits, current, first, NOISE)?;
        read_sinusoids(bits, current, first)?;
    }
    out.extended = bits.bit()?;
    out.left = bits.left();
    Ok(out)
}

/// Reads a header after its flag.
fn read_header(bits: &mut Bits<'_>) -> Result<Header, Error> {
    let three_db = bits.bit()?;
    let start = bits.read(4)? as u8;
    let stop = bits.read(4)? as u8;
    let crossover = bits.read(3)? as u8;
    bits.skip(2)?;
    let (first, second) = (bits.bit()?, bits.bit()?);
    let mut bands = BandSettings {
        start,
        stop,
        crossover,
        frequency_scale: 2,
        alter_scale: true,
        noise_bands: 2,
    };
    if first {
        bands.frequency_scale = bits.read(2)? as u8;
        bands.alter_scale = bits.bit()?;
        bands.noise_bands = bits.read(2)? as u8;
    }
    let mut adjust = AdjustSettings {
        limiter_bands: 2,
        limiter_gains: 2,
        interpolation: true,
        smoothing: false,
    };
    if second {
        adjust.limiter_bands = bits.read(2)? as u8;
        adjust.limiter_gains = bits.read(2)? as u8;
        adjust.interpolation = bits.bit()?;
        adjust.smoothing = !bits.bit()?;
    }
    Ok(Header {
        three_db,
        bands,
        adjust,
    })
}

/// Reads a time grid.
fn read_grid(bits: &mut Bits<'_>) -> Result<Grid, Error> {
    let mut grid = Grid {
        class: bits.read(2)? as u8,
        ..Grid::default()
    };
    if grid.class == 0 {
        grid.envelopes = 1 << bits.read(2)?;
        if grid.envelopes > MAX_ENVELOPES {
            return Err(bits.invalid("an SBR frame of more envelopes than SBR takes"));
        }
        let high = bits.bit()?;
        grid.high_resolution = [high; MAX_ENVELOPES];
        return Ok(grid);
    }
    let (from_start, from_end) = match grid.class {
        1 => {
            grid.end = bits.read(2)? as u8;
            (0, bits.read(2)? as usize)
        }
        2 => {
            grid.start = bits.read(2)? as u8;
            (bits.read(2)? as usize, 0)
        }
        _ => {
            grid.start = bits.read(2)? as u8;
            grid.end = bits.read(2)? as u8;
            (bits.read(2)? as usize, bits.read(2)? as usize)
        }
    };
    grid.from_start = from_start;
    grid.step_count = from_start + from_end;
    grid.envelopes = grid.step_count + 1;
    if grid.envelopes > MAX_ENVELOPES {
        return Err(bits.invalid("an SBR frame of more envelopes than SBR takes"));
    }
    for s in grid.steps.iter_mut().take(grid.step_count) {
        *s = bits.read(2)? as u8;
    }
    grid.pointer = bits.read(usize::BITS - grid.envelopes.leading_zeros())? as u8;
    let n = grid.envelopes;
    for e in 0..n {
        // Class 1 sends the resolutions last envelope first.
        let at = if grid.class == 1 { n - 1 - e } else { e };
        if let Some(r) = grid.high_resolution.get_mut(at) {
            *r = bits.bit()?;
        }
    }
    Ok(grid)
}

/// Reads one channel's delta directions: one bit per envelope, then per noise envelope.
fn read_directions(bits: &mut Bits<'_>, channel: &mut Channel) -> Result<(), Error> {
    for d in channel
        .envelope_time
        .iter_mut()
        .take(channel.grid.envelopes)
    {
        *d = bits.bit()?;
    }
    for d in channel
        .noise_time
        .iter_mut()
        .take(channel.grid.noise_envelopes())
    {
        *d = bits.bit()?;
    }
    Ok(())
}

/// Reads the inverse filtering modes: 2 bits per noise band.
fn read_inverse_filtering(
    bits: &mut Bits<'_>,
    setup: &Setup,
    channel: &mut Channel,
) -> Result<(), Error> {
    let count = noise_bands(setup);
    for m in channel.inverse_filtering.iter_mut().take(count) {
        *m = bits.read(2)? as u8;
    }
    Ok(())
}

/// Reads the sinusoid flags: a flag, then one per high-resolution band.
fn read_sinusoids(bits: &mut Bits<'_>, setup: &Setup, channel: &mut Channel) -> Result<(), Error> {
    channel.has_sinusoids = bits.bit()?;
    if channel.has_sinusoids {
        let count = setup.bands.high().len().saturating_sub(1);
        for s in channel.sinusoids.iter_mut().take(count) {
            *s = bits.bit()?;
        }
    }
    Ok(())
}

/// A channel pair coded apart: each field for both channels before the next. Without
/// `whole`, only as far as the inverse filtering modes.
fn read_pair(
    bits: &mut Bits<'_>,
    setup: &Setup,
    first: &mut Channel,
    second: &mut Channel,
    whole: bool,
) -> Result<(), Error> {
    first.grid = read_grid(bits)?;
    second.grid = read_grid(bits)?;
    read_directions(bits, first)?;
    read_directions(bits, second)?;
    read_inverse_filtering(bits, setup, first)?;
    read_inverse_filtering(bits, setup, second)?;
    if !whole {
        return Ok(());
    }
    read_envelopes(bits, setup, first, false)?;
    read_envelopes(bits, setup, second, false)?;
    read_noise(bits, setup, first, NOISE)?;
    read_noise(bits, setup, second, NOISE)?;
    read_sinusoids(bits, setup, first)?;
    read_sinusoids(bits, setup, second)
}

/// A coupled channel pair: one grid and one set of inverse filtering modes, the first
/// channel's values, then the second's balances. Without `whole`, only as far as the modes.
fn read_coupled(
    bits: &mut Bits<'_>,
    setup: &Setup,
    first: &mut Channel,
    second: &mut Channel,
    whole: bool,
) -> Result<(), Error> {
    first.grid = read_grid(bits)?;
    second.grid = first.grid;
    read_directions(bits, first)?;
    read_directions(bits, second)?;
    read_inverse_filtering(bits, setup, first)?;
    second.inverse_filtering = first.inverse_filtering;
    if !whole {
        return Ok(());
    }
    read_envelopes(bits, setup, first, false)?;
    read_noise(bits, setup, first, NOISE)?;
    read_envelopes(bits, setup, second, true)?;
    read_noise(bits, setup, second, NOISE_BALANCE)?;
    read_sinusoids(bits, setup, first)?;
    read_sinusoids(bits, setup, second)
}

#[cfg(test)]
mod tests;
