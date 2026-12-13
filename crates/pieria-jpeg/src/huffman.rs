//! Huffman tables made for the picture being encoded, as T.81 annex K.2 describes: each
//! symbol's code length from how often it's used (figure K.1), the counts of each length
//! limited to 16 bits (figure K.3) with the all-ones code left unused, the symbols ordered by
//! length (figure K.4), and their codes assigned as annex C does.

/// A table's symbols and code lengths, as a DHT segment gives them, with each symbol's code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Table {
    /// How many codes there are of each length from 1 to 16 bits (`BITS`).
    pub(crate) bits: [u8; 16],
    /// The symbols, shortest codes first (`HUFFVAL`).
    pub(crate) values: Vec<u8>,
    /// Each symbol's code and its length in bits, 0 for a symbol without one.
    codes: [(u16, u8); 256],
}

/// How often each of the 256 symbols is used.
pub(crate) type Counts = [u32; 256];

impl Table {
    /// The table that codes symbols used as often as `counts` says in the fewest bits, codes
    /// no longer than 16 bits and none all ones (annex K.2). Unused symbols get no code; a
    /// table for no symbols at all has none.
    pub(crate) fn optimal(counts: &Counts) -> Self {
        let sizes = code_sizes(counts);
        let mut bits = [0_u32; 258];
        for &size in &sizes {
            if size > 0
                && let Some(b) = bits.get_mut(usize::from(size))
            {
                *b += 1;
            }
        }
        limit(&mut bits);
        // Symbols by their code sizes before the limit, then by value (figure K.4); the
        // reserved symbol, 256, is left out.
        let mut order: Vec<(u16, u8)> = sizes
            .iter()
            .take(256)
            .enumerate()
            .filter(|&(_, &size)| size > 0)
            .map(|(symbol, &size)| (size, symbol as u8))
            .collect();
        order.sort_unstable();
        let values: Vec<u8> = order.iter().map(|&(_, symbol)| symbol).collect();
        let mut counted = [0_u8; 16];
        for (c, &b) in counted.iter_mut().zip(bits.iter().skip(1)) {
            *c = u8::try_from(b).unwrap_or(u8::MAX);
        }
        Self::new(counted, values)
    }

    /// The table a DHT segment's `bits` and `values` describe, with the codes annex C
    /// assigns: counting up from 0 within each length, shifted left a bit for the next.
    pub(crate) fn new(bits: [u8; 16], values: Vec<u8>) -> Self {
        let mut codes = [(0, 0); 256];
        let mut code: u32 = 0;
        let mut symbols = values.iter();
        for (length, &count) in (1_u8..).zip(&bits) {
            for _ in 0..count {
                if let Some(&symbol) = symbols.next()
                    && let Some(c) = codes.get_mut(usize::from(symbol))
                {
                    *c = (code as u16, length);
                }
                code += 1;
            }
            code <<= 1;
        }
        Self {
            bits,
            values,
            codes,
        }
    }

    /// `symbol`'s code and its length in bits; a length of 0 where it has none.
    pub(crate) fn code(&self, symbol: u8) -> (u16, u8) {
        self.codes
            .get(usize::from(symbol))
            .copied()
            .unwrap_or((0, 0))
    }
}

/// Each symbol's code length, with a reserved symbol (256) used once, from figure K.1:
/// the two least used groups of symbols are joined, each symbol in them a bit longer, until
/// one group is left. Among groups used equally, the one holding the larger symbol is taken.
fn code_sizes(counts: &Counts) -> [u16; 257] {
    let mut freq = [0_u64; 257];
    for (f, &c) in freq.iter_mut().zip(counts) {
        *f = u64::from(c);
    }
    if let Some(reserved) = freq.last_mut() {
        *reserved = 1;
    }
    let mut size = [0_u16; 257];
    // The next symbol in each symbol's group, joined as a chain.
    let mut others = [usize::MAX; 257];
    while let Some(v1) = least(&freq, None)
        && let Some(v2) = least(&freq, Some(v1))
    {
        let joined = freq.get(v2).copied().unwrap_or(0);
        if let Some(f) = freq.get_mut(v1) {
            *f += joined;
        }
        if let Some(f) = freq.get_mut(v2) {
            *f = 0;
        }
        let mut last = v1;
        for v in chain(&others, v1) {
            if let Some(s) = size.get_mut(v) {
                *s += 1;
            }
            last = v;
        }
        if let Some(o) = others.get_mut(last) {
            *o = v2;
        }
        for v in chain(&others, v2) {
            if let Some(s) = size.get_mut(v) {
                *s += 1;
            }
        }
    }
    size
}

/// The symbols of the group starting at `first`, in order.
fn chain(others: &[usize; 257], first: usize) -> impl Iterator<Item = usize> + '_ {
    std::iter::successors(Some(first), |&v| {
        others.get(v).copied().filter(|&n| n != usize::MAX)
    })
}

/// The symbol, other than `but`, of the smallest count above 0: the largest such symbol where
/// several share it.
fn least(freq: &[u64; 257], but: Option<usize>) -> Option<usize> {
    freq.iter()
        .enumerate()
        .filter(|&(v, &f)| f > 0 && Some(v) != but)
        .min_by(|(va, fa), (vb, fb)| fa.cmp(fb).then(vb.cmp(va)))
        .map(|(v, _)| v)
}

/// Figure K.3: codes longer than 16 bits made shorter, two at a time, by moving a shorter one
/// down; then the reserved symbol's code, one of the longest, taken out.
fn limit(bits: &mut [u32; 258]) {
    let get = |bits: &[u32; 258], i: usize| bits.get(i).copied().unwrap_or(0);
    let add = |bits: &mut [u32; 258], i: usize, n: i64| {
        if let Some(b) = bits.get_mut(i) {
            *b = u32::try_from(i64::from(*b) + n).unwrap_or(0);
        }
    };
    let mut i = bits.len() - 1;
    while i > 16 {
        if get(bits, i) == 0 {
            i -= 1;
            continue;
        }
        let mut j = i - 2;
        while j > 0 && get(bits, j) == 0 {
            j -= 1;
        }
        add(bits, i, -2);
        add(bits, i - 1, 1);
        add(bits, j + 1, 2);
        add(bits, j, -1);
    }
    while i > 0 && get(bits, i) == 0 {
        i -= 1;
    }
    add(bits, i, -1);
}

/// The size category of a coefficient or difference `v` (tables F.1 and F.2) and the bits
/// that follow its code: `v`'s low bits when it's positive, those of `v − 1` when negative.
pub(crate) fn category(v: i32) -> (u8, u16) {
    let size = (32 - v.unsigned_abs().leading_zeros()) as u8;
    let bits = if v < 0 { v - 1 } else { v };
    let mask = (1_u32 << size) - 1;
    (size, (bits as u32 & mask) as u16)
}

/// Bits written most significant first, a 0 byte put after each 0xFF byte so it can't be read
/// as a marker (F.1.2.3).
#[derive(Debug, Default)]
pub(crate) struct Bits {
    pub(crate) out: Vec<u8>,
    held: u64,
    count: u32,
}

impl Bits {
    /// Bits written after `out`.
    pub(crate) fn after(out: Vec<u8>) -> Self {
        Self {
            out,
            held: 0,
            count: 0,
        }
    }

    /// Writes the low `length` bits of `value`, at most 16.
    pub(crate) fn put(&mut self, value: u16, length: u8) {
        let length = u32::from(length.min(16));
        let mask = (1_u64 << length) - 1;
        self.held = (self.held << length) | (u64::from(value) & mask);
        self.count += length;
        while self.count >= 8 {
            self.count -= 8;
            let byte = (self.held >> self.count) as u8;
            self.out.push(byte);
            if byte == 0xFF {
                self.out.push(0);
            }
        }
        self.held &= (1_u64 << self.count) - 1;
    }

    /// Fills the last byte with 1 bits, as F.1.2.3 asks.
    pub(crate) fn pad(&mut self) {
        let left = (8 - self.count % 8) % 8;
        self.put(0xFF, left as u8);
    }
}

#[cfg(test)]
mod tests;
