//! Codebooks (Vorbis I, 3): each entry's codeword length, from which the Huffman codewords
//! follow, and for vector quantization each entry's values, from a lattice (lookup type 1) or a
//! list (type 2).

use pieria_core::{Error, Limits};

use crate::bits::{Bits, ilog};
use crate::setup::{invalid, short};

/// The bits a codebook's first lookup covers: codewords this long or shorter decode in one step.
const TABLE_BITS: u32 = 10;

/// A codebook, ready to decode.
#[derive(Debug, Clone)]
pub(crate) struct Codebook {
    /// The values in each vector.
    pub(crate) dimensions: usize,
    /// For each `TABLE_BITS` (or fewer) next bits of a packet: the entry whose codeword they
    /// start with and the codeword's length, as `entry << 8 | length`, or 0 where only a longer
    /// codeword starts with them.
    table: Vec<u32>,
    table_bits: u32,
    /// The codewords longer than `table_bits`, as (length, codeword read first bit highest,
    /// entry), sorted.
    long: Vec<(u8, u32, u32)>,
    /// Each entry's vector, `dimensions` values each, for codebooks with a lookup.
    values: Vec<f32>,
}

impl Codebook {
    /// Reads a codebook from a setup header.
    pub(crate) fn read(b: &mut Bits<'_>, limits: &Limits) -> Result<Self, Error> {
        if b.read(24).ok_or(short())? != 0x56_4342 {
            return Err(invalid("a Vorbis codebook without its sync pattern"));
        }
        let dimensions = b.read(16).ok_or(short())? as usize;
        let entries = b.read(24).ok_or(short())?;
        if dimensions == 0 {
            return Err(invalid("a Vorbis codebook of no dimensions"));
        }
        let lengths = lengths(b, entries, limits)?;
        let (table, table_bits, long) = huffman(&lengths, limits)?;
        let values = lookup(b, entries, dimensions, limits)?;
        Ok(Self {
            dimensions,
            table,
            table_bits,
            long,
            values,
        })
    }

    /// Whether the codebook has vectors, for use in vector context.
    pub(crate) fn has_values(&self) -> bool {
        !self.values.is_empty()
    }

    /// Reads one codeword and gives its entry, or `None` at the end of the packet.
    #[inline(always)]
    pub(crate) fn entry(&self, b: &mut Bits<'_>) -> Option<u32> {
        let (bits, have) = b.peek(self.table_bits);
        let hit = self.table.get(bits as usize).copied().unwrap_or(0);
        let len = hit & 0xFF;
        if len != 0 {
            if len > have {
                return None;
            }
            b.skip(len);
            return Some(hit >> 8);
        }
        self.entry_long(b)
    }

    /// Reads a codeword longer than the first lookup covers, a bit at a time.
    fn entry_long(&self, b: &mut Bits<'_>) -> Option<u32> {
        let mut code = 0u32;
        for len in 1..=32u8 {
            code = (code << 1) | b.read(1)?;
            if u32::from(len) <= self.table_bits {
                continue;
            }
            if let Ok(i) = self
                .long
                .binary_search_by_key(&(len, code), |&(l, c, _)| (l, c))
            {
                return self.long.get(i).map(|&(_, _, e)| e);
            }
        }
        None
    }

    /// Entry `entry`'s vector, for a codebook of `D` dimensions.
    #[inline]
    pub(crate) fn vector_of<const D: usize>(&self, entry: u32) -> Option<&[f32; D]> {
        self.values
            .get(entry as usize * D..)
            .and_then(<[f32]>::first_chunk::<D>)
    }

    /// Entry `entry`'s vector.
    #[inline]
    pub(crate) fn vector(&self, entry: u32) -> &[f32] {
        let start = entry as usize * self.dimensions;
        self.values
            .get(start..start + self.dimensions)
            .unwrap_or_default()
    }
}

/// Each entry's codeword length, 0 for an entry not used (Vorbis I, 3.2.1).
fn lengths(b: &mut Bits<'_>, entries: u32, limits: &Limits) -> Result<Vec<u8>, Error> {
    // Every entry takes a bit at least, unless the lengths come in runs.
    let ordered = b.flag().ok_or(short())?;
    let count = limits.elements(u64::from(entries), 0)?;
    let mut lengths = vec![0u8; count];
    if ordered {
        let mut length = b.read(5).ok_or(short())? + 1;
        let mut at = 0u32;
        while at < entries {
            if length > 32 {
                return Err(invalid("a Vorbis codeword longer than 32 bits"));
            }
            let run = b.read(ilog(entries - at)).ok_or(short())?;
            let end = at
                .checked_add(run)
                .filter(|&end| end <= entries)
                .ok_or(invalid(
                    "a Vorbis codebook's lengths running past its entries",
                ))?;
            for slot in lengths
                .get_mut(at as usize..end as usize)
                .unwrap_or_default()
            {
                *slot = length as u8;
            }
            at = end;
            length += 1;
        }
        return Ok(lengths);
    }
    let sparse = b.flag().ok_or(short())?;
    if !sparse && b.left() < u64::from(entries) * 5 {
        return Err(short());
    }
    for slot in &mut lengths {
        if !sparse || b.flag().ok_or(short())? {
            *slot = (b.read(5).ok_or(short())? + 1) as u8;
        }
    }
    Ok(lengths)
}

/// The decoding tables for codeword `lengths`, whose codewords are given in entry order, each
/// the first free one of its length (Vorbis I, 3.2.1): the first lookup, its bits, and the long
/// codewords.
type Tables = (Vec<u32>, u32, Vec<(u8, u32, u32)>);

fn huffman(lengths: &[u8], limits: &Limits) -> Result<Tables, Error> {
    let used = lengths.iter().filter(|&&l| l > 0).count();
    let longest = u32::from(lengths.iter().copied().max().unwrap_or(0));
    let table_bits = longest.clamp(1, TABLE_BITS);
    let mut table = vec![0u32; 1 << table_bits];
    let mut long = Vec::new();
    if used == 1 {
        // One codeword, of length 1 as the errata asks: either bit value gives the entry.
        let entry = lengths.iter().position(|&l| l > 0).unwrap_or(0) as u32;
        if lengths.get(entry as usize) != Some(&1) {
            return Err(invalid(
                "a Vorbis codebook's single codeword not of length 1",
            ));
        }
        table.fill(entry << 8 | 1);
        return Ok((table, table_bits, long));
    }
    // free[l]: the first free codeword of length l, its first bit in bit 31, or none.
    let mut free: [Option<u32>; 33] = [None; 33];
    free[0] = Some(0);
    for (entry, &len) in lengths.iter().enumerate() {
        if len == 0 {
            continue;
        }
        let len = usize::from(len);
        let from = (1..=len)
            .rev()
            .find(|&l| free.get(l).copied().flatten().is_some());
        let from = match from {
            Some(l) => l,
            None if free[0].is_some() => 0,
            None => return Err(invalid("a Vorbis codebook with too many codewords")),
        };
        let code = free.get_mut(from).and_then(Option::take).unwrap_or(0);
        if from == 0 {
            free[0] = None;
        }
        // The path down from `from` to `len` leaves a free right branch at each level.
        for l in from + 1..=len {
            if let Some(slot) = free.get_mut(l) {
                *slot = Some(code | (1u32 << (32 - l)));
            }
        }
        place(
            &mut table,
            table_bits,
            &mut long,
            entry as u32,
            len as u32,
            code,
        )?;
    }
    if free.iter().any(Option::is_some) {
        return Err(invalid("a Vorbis codebook whose codewords leave gaps"));
    }
    limits.elements(long.len() as u64, 0)?;
    long.sort_unstable();
    Ok((table, table_bits, long))
}

/// Puts codeword `code` (its first bit in bit 31) of `len` bits for `entry` in the tables.
fn place(
    table: &mut [u32],
    table_bits: u32,
    long: &mut Vec<(u8, u32, u32)>,
    entry: u32,
    len: u32,
    code: u32,
) -> Result<(), Error> {
    if len > table_bits {
        long.push((len as u8, code >> (32 - len), entry));
        return Ok(());
    }
    // The packet gives the codeword's first bit first, so the lookup's index holds it reversed.
    let reversed = (code >> (32 - len)).reverse_bits() >> (32 - len);
    for fill in 0..1u32 << (table_bits - len) {
        let at = (reversed | fill << len) as usize;
        let slot = table
            .get_mut(at)
            .ok_or(invalid("a Vorbis codeword out of place"))?;
        *slot = entry << 8 | len;
    }
    Ok(())
}

/// Each entry's vector, `dimensions` values each, if the codebook has a lookup (Vorbis I, 3.2.1
/// and 3.3): from a lattice of `lookup1_values` multiplicands per dimension (type 1), or a list
/// of `entries × dimensions` (type 2), each `multiplicand × delta + minimum`, summed along the
/// vector where `sequence_p` asks.
fn lookup(
    b: &mut Bits<'_>,
    entries: u32,
    dimensions: usize,
    limits: &Limits,
) -> Result<Vec<f32>, Error> {
    let kind = b.read(4).ok_or(short())?;
    if kind == 0 {
        return Ok(Vec::new());
    }
    if kind > 2 {
        return Err(invalid("a Vorbis codebook lookup type other than 0 to 2"));
    }
    let minimum = float32_unpack(b.read(32).ok_or(short())?);
    let delta = float32_unpack(b.read(32).ok_or(short())?);
    let value_bits = b.read(4).ok_or(short())? + 1;
    let sequence = b.flag().ok_or(short())?;
    let per_dimension = lookup1_values(entries, dimensions as u32);
    let count = match kind {
        1 => u64::from(per_dimension),
        _ => u64::from(entries) * dimensions as u64,
    };
    if b.left() < count * u64::from(value_bits) {
        return Err(short());
    }
    let mut multiplicands = Vec::with_capacity(limits.elements(count, 0)?);
    for _ in 0..count {
        multiplicands.push(b.read(value_bits).ok_or(short())?);
    }
    let total = u64::from(entries) * dimensions as u64;
    limits.allocation(total * 4, 0)?;
    let mut values = Vec::with_capacity(total as usize);
    for entry in 0..u64::from(entries) {
        let mut last = 0.0f32;
        let mut divisor = 1u64;
        for i in 0..dimensions as u64 {
            let at = match kind {
                1 => (entry / divisor) % u64::from(per_dimension.max(1)),
                _ => entry * dimensions as u64 + i,
            };
            divisor = divisor.saturating_mul(u64::from(per_dimension));
            let m = multiplicands.get(at as usize).copied().unwrap_or(0);
            let value = m as f32 * delta + minimum + last;
            if sequence {
                last = value;
            }
            values.push(value);
        }
    }
    Ok(values)
}

/// A float as the setup header packs it (Vorbis I, 9.2.2): a 21-bit mantissa, a sign and a
/// 10-bit exponent biased by 788.
pub(crate) fn float32_unpack(packed: u32) -> f32 {
    let mantissa = f64::from(packed & 0x1F_FFFF);
    let exponent = ((packed & 0x7FE0_0000) >> 21) as i32;
    let signed = if packed & 0x8000_0000 != 0 {
        -mantissa
    } else {
        mantissa
    };
    (signed * 2f64.powi(exponent - 788)) as f32
}

/// The largest whole number whose `dimensions`th power is at most `entries` (Vorbis I, 9.2.3).
pub(crate) fn lookup1_values(entries: u32, dimensions: u32) -> u32 {
    let guess = f64::from(entries)
        .powf(1.0 / f64::from(dimensions.max(1)))
        .floor() as u32;
    let fits = |r: u32| {
        u64::from(r)
            .checked_pow(dimensions)
            .is_some_and(|p| p <= u64::from(entries))
    };
    let mut r = guess.saturating_add(1);
    while r > 0 && !fits(r) {
        r -= 1;
    }
    r
}

#[cfg(test)]
mod tests;
