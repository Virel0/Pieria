//! Reading envelopes and noise floors with the measured code books
//! (`docs/observations/aac-sbr-tables.md`, `docs/observations/aac-sbr-syntax.md`).

use pieria_core::Error;

use super::{Channel, MAX_BANDS, Setup};
use crate::bits::Bits;
use crate::tables::{
    BALANCE_1_5_FREQUENCY, BALANCE_1_5_TIME, BALANCE_3_FREQUENCY, BALANCE_3_TIME,
    ENVELOPE_1_5_FREQUENCY, ENVELOPE_1_5_TIME, ENVELOPE_3_FREQUENCY, ENVELOPE_3_TIME,
    NOISE_BALANCE_TIME, NOISE_FREQUENCY, NOISE_FREQUENCY_UNREAD, NOISE_TIME, NOISE_TIME_UNREAD,
};

/// A code book: codeword, length and value, shortest first.
type Book = &'static [(u32, u8, i8)];

/// The books a set of values is read with.
#[derive(Clone, Copy)]
pub(super) struct Books {
    frequency: Book,
    time: Book,
    /// Codewords of each book whose values ffmpeg refuses.
    unread: [&'static [(u32, u8)]; 2],
    /// The raw first value's width in bits.
    raw: u32,
    /// The largest raw first value ffmpeg takes.
    largest: u32,
}

const LEVEL_1_5: Books = Books {
    frequency: &ENVELOPE_1_5_FREQUENCY,
    time: &ENVELOPE_1_5_TIME,
    unread: [&[], &[]],
    raw: 7,
    largest: 127,
};
const LEVEL_3: Books = Books {
    frequency: &ENVELOPE_3_FREQUENCY,
    time: &ENVELOPE_3_TIME,
    unread: [&[], &[]],
    raw: 6,
    largest: 63,
};
const BALANCE_1_5: Books = Books {
    frequency: &BALANCE_1_5_FREQUENCY,
    time: &BALANCE_1_5_TIME,
    unread: [&[], &[]],
    raw: 6,
    largest: 63,
};
const BALANCE_3: Books = Books {
    frequency: &BALANCE_3_FREQUENCY,
    time: &BALANCE_3_TIME,
    unread: [&[], &[]],
    raw: 5,
    largest: 31,
};
/// A channel's noise floors: ffmpeg refuses a floor of 31.
pub(super) const NOISE: Books = Books {
    frequency: &NOISE_FREQUENCY,
    time: &NOISE_TIME,
    unread: [&NOISE_FREQUENCY_UNREAD, &NOISE_TIME_UNREAD],
    raw: 5,
    largest: 30,
};
/// The balances of a coupled pair's noise floors, in 3 dB steps whatever the header says;
/// ffmpeg refuses raw values from 16 up.
pub(super) const NOISE_BALANCE: Books = Books {
    frequency: &BALANCE_3_FREQUENCY,
    time: &NOISE_BALANCE_TIME,
    unread: [&[], &[]],
    raw: 5,
    largest: 15,
};

/// The noise bands a setup has.
pub(super) fn noise_bands(setup: &Setup) -> usize {
    setup.bands.noise().len().saturating_sub(1)
}

/// Reads one channel's envelopes: levels, or with `balance` a coupled pair's balances. One
/// envelope in a fixed grid is in 1.5 dB steps whatever the header says.
pub(super) fn read_envelopes(
    bits: &mut Bits<'_>,
    setup: &Setup,
    channel: &mut Channel,
    balance: bool,
) -> Result<(), Error> {
    let grid = channel.grid;
    let three_db = setup.header.three_db && !(grid.class == 0 && grid.envelopes == 1);
    let books = match (balance, three_db) {
        (false, false) => LEVEL_1_5,
        (false, true) => LEVEL_3,
        (true, false) => BALANCE_1_5,
        (true, true) => BALANCE_3,
    };
    let high = setup.bands.high().len().saturating_sub(1);
    let low = setup.bands.low().len().saturating_sub(1);
    let resolutions = grid.high_resolution.iter().zip(&channel.envelope_time);
    for ((&high_resolution, &time), values) in
        resolutions.zip(&mut channel.envelopes).take(grid.envelopes)
    {
        let count = if high_resolution { high } else { low };
        read_values(bits, books, time, values, count)?;
    }
    Ok(())
}

/// Reads one channel's noise floors with `books`.
pub(super) fn read_noise(
    bits: &mut Bits<'_>,
    setup: &Setup,
    channel: &mut Channel,
    books: Books,
) -> Result<(), Error> {
    let count = noise_bands(setup);
    for (&time, values) in channel
        .noise_time
        .iter()
        .zip(&mut channel.noise)
        .take(channel.grid.noise_envelopes())
    {
        read_values(bits, books, time, values, count)?;
    }
    Ok(())
}

/// Reads `count` values: across time, a codeword each; across frequency, a raw value then a
/// codeword for each further band. A raw value past the books' largest is refused.
fn read_values(
    bits: &mut Bits<'_>,
    books: Books,
    time: bool,
    values: &mut [i8; MAX_BANDS],
    count: usize,
) -> Result<(), Error> {
    let values = values
        .get_mut(..count)
        .ok_or(bits.invalid("an SBR table of more bands than SBR has"))?;
    let (book, unread, rest) = if time {
        (books.time, books.unread[1], values)
    } else {
        let Some((first, rest)) = values.split_first_mut() else {
            return Ok(());
        };
        let raw = bits.read(books.raw)?;
        if raw > books.largest {
            return Err(bits.invalid("an SBR raw value ffmpeg refuses"));
        }
        *first = raw as i8;
        (books.frequency, books.unread[0], rest)
    };
    for v in rest {
        *v = codeword(bits, book, unread)?;
    }
    Ok(())
}

/// Reads one codeword of `book`; one in `unread` is refused.
fn codeword(bits: &mut Bits<'_>, book: Book, unread: &[(u32, u8)]) -> Result<i8, Error> {
    const LONGEST: u32 = 20;
    let next = bits.peek(LONGEST);
    let starts = |code: u32, len: u8| next >> (LONGEST - u32::from(len).min(LONGEST)) == code;
    if let Some(&(_, len, value)) = book.iter().find(|&&(c, l, _)| starts(c, l)) {
        bits.skip(usize::from(len))?;
        return Ok(value);
    }
    if unread.iter().any(|&(c, l)| starts(c, l)) {
        return Err(bits.invalid("an SBR noise floor ffmpeg refuses"));
    }
    Err(bits.invalid("an SBR codeword not in its book"))
}
