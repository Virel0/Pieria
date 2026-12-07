//! Reading each envelope's values: a flag for across time, then a codeword per band, each a step
//! from the band before (across frequency, from 0) or from the same band of the envelope before
//! (across time), as `docs/observations/aac-ps-syntax.md` measured them.

use super::{Envelope, MAX_BANDS, MAX_ENVELOPES, MAX_PHASE_BANDS};
use crate::bits::Bits;
use crate::tables::{
    PS_ICC_FREQUENCY, PS_ICC_TIME, PS_IID_COARSE_FREQUENCY, PS_IID_COARSE_TIME,
    PS_IID_FINE_FREQUENCY, PS_IID_FINE_TIME, PS_IPD_FREQUENCY, PS_IPD_TIME, PS_OPD_FREQUENCY,
    PS_OPD_TIME,
};
use pieria_core::Error;

/// A code book: codeword, length, value in steps.
type Book = &'static [(u32, u8, i8)];

/// The longest codeword of any book.
const LONGEST: u32 = 20;
/// Phase steps per turn: IPD and OPD wrap around.
const PHASE_STEPS: i16 = 8;

/// IID's or ICC's books and the range ffmpeg takes.
#[derive(Debug, Clone, Copy)]
pub(super) struct Levels {
    frequency: Book,
    time: Book,
    low: i16,
    high: i16,
}

impl Levels {
    /// ICC: values 0 to 7.
    pub(super) const ICC: Self = Self {
        frequency: &PS_ICC_FREQUENCY,
        time: &PS_ICC_TIME,
        low: 0,
        high: 7,
    };

    /// Whether the first `bands` of `values` are in range.
    pub(super) fn holds(&self, values: &[i8; MAX_BANDS], bands: usize) -> bool {
        values
            .iter()
            .take(bands)
            .all(|&v| (self.low..=self.high).contains(&i16::from(v)))
    }

    /// IID: values from -15 to 15 when `fine`, from -7 to 7 otherwise.
    pub(super) fn iid(fine: bool) -> Self {
        if fine {
            Self {
                frequency: &PS_IID_FINE_FREQUENCY,
                time: &PS_IID_FINE_TIME,
                low: -15,
                high: 15,
            }
        } else {
            Self {
                frequency: &PS_IID_COARSE_FREQUENCY,
                time: &PS_IID_COARSE_TIME,
                low: -7,
                high: 7,
            }
        }
    }
}

/// The row an envelope steps from across time: the envelope before it, or for the first, the
/// last frame's last.
fn from_row(e: usize, previous: usize) -> usize {
    e.checked_sub(1)
        .unwrap_or(previous.saturating_sub(1))
        .min(MAX_ENVELOPES - 1)
}

/// Reads `n` envelopes' IID or ICC in `levels.1` bands into `rows` (`levels` None: left out,
/// so every row zero); `previous` the envelopes the last frame held; `field` picks IID or ICC.
/// Values out of range are refused.
pub(super) fn read_levels(
    bits: &mut Bits<'_>,
    levels: Option<(Levels, usize)>,
    rows: &mut [Envelope; MAX_ENVELOPES],
    n: usize,
    previous: usize,
    field: fn(&mut Envelope) -> &mut [i8; MAX_BANDS],
) -> Result<(), Error> {
    let Some((levels, bands)) = levels else {
        for row in rows.iter_mut() {
            *field(row) = [0; MAX_BANDS];
        }
        return Ok(());
    };
    for e in 0..n.min(MAX_ENVELOPES) {
        let from = rows
            .get_mut(from_row(e, previous))
            .map_or([0; MAX_BANDS], |r| *field(r));
        let time = bits.bit()?;
        let book = if time { levels.time } else { levels.frequency };
        let mut values = [0i8; MAX_BANDS];
        let mut across = 0i16;
        for (v, f) in values.iter_mut().zip(from.iter()).take(bands) {
            let step = i16::from(codeword(bits, book)?);
            let value = if time {
                i16::from(*f) + step
            } else {
                across += step;
                across
            };
            if !(levels.low..=levels.high).contains(&value) {
                return Err(bits.invalid("a parametric stereo value out of its range"));
            }
            *v = value as i8;
        }
        if let Some(row) = rows.get_mut(e) {
            let row = field(row);
            for (to, v) in row.iter_mut().zip(values).take(bands) {
                *to = v;
            }
        }
    }
    Ok(())
}

/// Reads `n` envelopes' IPD, then OPD, each in `bands` bands, into `rows`; `previous` the
/// envelopes the last frame held. Steps wrap around modulo 8.
pub(super) fn read_phases(
    bits: &mut Bits<'_>,
    rows: &mut [Envelope; MAX_ENVELOPES],
    n: usize,
    previous: usize,
    bands: usize,
) -> Result<(), Error> {
    for e in 0..n.min(MAX_ENVELOPES) {
        let from = rows.get(from_row(e, previous)).copied().unwrap_or_default();
        let ipd = read_phase(bits, bands, [&PS_IPD_FREQUENCY, &PS_IPD_TIME], &from.ipd)?;
        let opd = read_phase(bits, bands, [&PS_OPD_FREQUENCY, &PS_OPD_TIME], &from.opd)?;
        if let Some(row) = rows.get_mut(e) {
            for (to, v) in row.ipd.iter_mut().zip(ipd).take(bands) {
                *to = v;
            }
            for (to, v) in row.opd.iter_mut().zip(opd).take(bands) {
                *to = v;
            }
        }
    }
    Ok(())
}

/// Reads one envelope's IPD or OPD: a flag for across time, then a codeword per band.
fn read_phase(
    bits: &mut Bits<'_>,
    bands: usize,
    books: [Book; 2],
    from: &[i8; MAX_PHASE_BANDS],
) -> Result<[i8; MAX_PHASE_BANDS], Error> {
    let [frequency, across_time] = books;
    let time = bits.bit()?;
    let book = if time { across_time } else { frequency };
    let mut values = [0i8; MAX_PHASE_BANDS];
    let mut across = 0i16;
    for (v, f) in values.iter_mut().zip(from.iter()).take(bands) {
        let step = i16::from(codeword(bits, book)?);
        let start = if time { i16::from(*f) } else { across };
        across = (start + step).rem_euclid(PHASE_STEPS);
        *v = across as i8;
    }
    Ok(values)
}

/// Reads one codeword of `book`.
fn codeword(bits: &mut Bits<'_>, book: Book) -> Result<i8, Error> {
    let next = bits.peek(LONGEST);
    let starts = |code: u32, len: u8| next >> (LONGEST - u32::from(len).min(LONGEST)) == code;
    let &(_, len, value) = book
        .iter()
        .find(|&&(c, l, _)| starts(c, l))
        .ok_or(bits.invalid("a parametric stereo codeword not in its book"))?;
    bits.skip(usize::from(len))?;
    Ok(value)
}
