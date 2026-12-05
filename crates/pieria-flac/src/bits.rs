//! A bit reader for the body of FLAC frames, built for speed: it holds up to 64 bits at a time
//! and refills them eight bytes at a time, so a Rice code (a unary count and a few bits) usually
//! takes one leading-zero count and two shifts. `pieria_bits::BitReader` reads headers a bit
//! field at a time and is too slow for millions of residuals.

use pieria_core::Error;

/// The most bits [`Bits::read`] reads at once. After a refill at least 56 bits are held, unless
/// the data ends first.
pub(crate) const MAX_READ: u32 = 56;

/// The largest Rice parameter for which every code that fits the 63 bits a reader can hold
/// unfolds to less than 2^32: a quotient of at most 62 - k, times 2^k, plus 2^k - 1, is below
/// 2^32 for k = 26 (37 times 2^26) and not for k = 27 (36 times 2^27).
const SHORT_RICE: u32 = 26;

/// Reads `data` most significant bit first.
#[derive(Debug, Clone)]
pub(crate) struct Bits<'a> {
    data: &'a [u8],
    /// The next byte of `data` to load.
    next: usize,
    /// The bits loaded and not yet read, from the most significant bit down. Bits below the
    /// first `held` are either zero or the data's next bits, so loading them again changes
    /// nothing.
    cache: u64,
    /// How many bits of `cache` are loaded and not yet read.
    held: u32,
}

impl<'a> Bits<'a> {
    /// A reader at the first bit of `data`.
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            next: 0,
            cache: 0,
            held: 0,
        }
    }

    /// How many whole bytes have been read; a byte partly read counts as read.
    pub(crate) fn bytes_read(&self) -> usize {
        self.next - (self.held / 8) as usize
    }

    /// Loads as many whole bytes as fit.
    #[inline(always)]
    fn refill(&mut self) {
        if self.held > 56 {
            return;
        }
        let mut state = (self.next, self.cache, self.held);
        refill(self.data, &mut state);
        (self.next, self.cache, self.held) = state;
    }

    /// Drops the next `n` bits, which must be held.
    #[inline(always)]
    fn consume(&mut self, n: u32) {
        self.cache = self.cache.checked_shl(n).unwrap_or(0);
        self.held -= n;
    }

    /// The next `n` bits as a number; `n` may be 0 to [`MAX_READ`].
    #[inline(always)]
    pub(crate) fn read(&mut self, n: u32) -> Result<u64, Error> {
        if n > MAX_READ {
            return Err(self.short(n));
        }
        if self.held < n {
            self.refill();
            if self.held < n {
                return Err(self.short(n));
            }
        }
        let value = self.cache.checked_shr(64 - n).unwrap_or(0);
        self.consume(n);
        Ok(value)
    }

    /// The next `n` bits as a two's complement number; `n` may be 0 to [`MAX_READ`].
    #[inline(always)]
    pub(crate) fn read_signed(&mut self, n: u32) -> Result<i64, Error> {
        let value = self.read(n)?;
        let unused = 64 - n;
        // Shift the sign bit to the top and back down, copying it into the bits above.
        Ok((value.checked_shl(unused).unwrap_or(0) as i64)
            .checked_shr(unused)
            .unwrap_or(0))
    }

    /// The next bit.
    pub(crate) fn read_bit(&mut self) -> Result<bool, Error> {
        Ok(self.read(1)? == 1)
    }

    /// A unary number: zero bits ended by a one bit, counted. Counting stops with an error once
    /// past `max`, so a long run of zeros costs no more than needed; a short count past `max`
    /// found among the bits already held is returned, for the caller to refuse.
    #[inline(always)]
    pub(crate) fn read_unary(&mut self, max: u64) -> Result<u64, Error> {
        let zeros = self.cache.leading_zeros();
        if zeros < self.held {
            self.consume(zeros + 1);
            return Ok(u64::from(zeros));
        }
        self.read_unary_slowly(max)
    }

    /// [`Bits::read_unary`] when the cache doesn't hold the ending one bit.
    fn read_unary_slowly(&mut self, max: u64) -> Result<u64, Error> {
        let mut count = 0u64;
        loop {
            self.refill();
            let zeros = self.cache.leading_zeros();
            if zeros < self.held {
                self.consume(zeros + 1);
                count += u64::from(zeros);
                break;
            }
            if self.held == 0 {
                return Err(self.short(1));
            }
            count += u64::from(self.held);
            self.consume(self.held);
            if count > max {
                break;
            }
        }
        if count > max {
            return Err(Error::Invalid {
                at: self.position(),
                what: "a unary number too large",
            });
        }
        Ok(count)
    }

    /// Rice codes with parameter `k`, 0 to 30, unfolded into signed numbers (RFC 9639,
    /// 9.2.7.2), one for each of `out`, each passed through `put`. A folded number must fit 32
    /// bits, as residuals are below 2^31 in size (9.2.7.3).
    ///
    /// This is the loop most of decoding's time goes to, so it works on a copy of the reader's
    /// state, which stays in registers, and takes a code whole wherever the bits held cover it:
    /// one leading-zero count and a few shifts.
    #[inline(always)]
    pub(crate) fn read_rice<T>(
        &mut self,
        k: u32,
        out: &mut [T],
        put: impl Fn(i64) -> T,
    ) -> Result<(), Error> {
        if k <= SHORT_RICE {
            self.read_rice_as::<T, false>(k, out, put)
        } else {
            self.read_rice_as::<T, true>(k, out, put)
        }
    }

    /// [`Bits::read_rice`], checking each quotient against the largest a residual allows if
    /// `CHECK`: with `k` up to [`SHORT_RICE`], a code that fits the bits held can't exceed it.
    #[inline(always)]
    fn read_rice_as<T, const CHECK: bool>(
        &mut self,
        k: u32,
        out: &mut [T],
        put: impl Fn(i64) -> T,
    ) -> Result<(), Error> {
        let max_quotient = u64::from(u32::MAX) >> k;
        let mut state = (self.next, self.cache, self.held);
        for x in out.iter_mut() {
            // Refilled only when the bits held may not cover a code with a short unary part,
            // which with small parameters is every few codes.
            if state.2 < k + 16 {
                refill(self.data, &mut state);
            }
            let (_, cache, held) = state;
            let zeros = cache.leading_zeros();
            let len = zeros + 1 + k;
            let folded = if len <= held && (!CHECK || u64::from(zeros) <= max_quotient) {
                // The code starts with the unary count's ending one bit at the top, then its k
                // low bits.
                let code = cache << zeros;
                let low = (code & (u64::MAX >> 1)) >> (63 - k);
                state.1 = code << (k + 1);
                state.2 = held - len;
                (u64::from(zeros) << k) | low
            } else {
                (self.next, self.cache, self.held) = state;
                let quotient = self.read_unary(max_quotient)?;
                if quotient > max_quotient {
                    return Err(Error::Invalid {
                        at: self.position(),
                        what: "a residual too large",
                    });
                }
                let folded = (quotient << k) | self.read(k)?;
                state = (self.next, self.cache, self.held);
                folded
            };
            *x = put((folded >> 1) as i64 ^ -((folded & 1) as i64));
        }
        (self.next, self.cache, self.held) = state;
        Ok(())
    }

    /// Drops bits up to the next byte boundary.
    pub(crate) fn align(&mut self) {
        self.consume(self.held % 8);
    }

    /// The byte the next bit is in.
    pub(crate) fn position(&self) -> u64 {
        u64::try_from(self.bytes_read()).unwrap_or(u64::MAX)
    }

    fn short(&self, n: u32) -> Error {
        if n > MAX_READ {
            return Error::Invalid {
                at: self.position(),
                what: "more bits asked for at once than the reader holds",
            };
        }
        Error::Truncated {
            at: u64::try_from(self.data.len()).unwrap_or(u64::MAX),
        }
    }
}

/// Loads as many whole bytes of `data` as fit into a reader's state: the next byte to load,
/// the bits held and how many. Afterwards at least 56 bits are held, unless the data ends
/// first, and never 64, so a shift by what's held never overflows.
#[inline(always)]
fn refill(data: &[u8], (next, cache, held): &mut (usize, u64, u32)) {
    if let Some(chunk) = data.get(*next..next.wrapping_add(8)) {
        let word = u64::from_be_bytes(chunk.try_into().unwrap_or([0; 8]));
        *cache |= word >> *held;
        // Where the next load starts depends only on this one, not on the codes read until
        // then, so it can begin long before its bits are needed.
        *next += ((63 - *held) / 8) as usize;
        *held |= 56;
    } else {
        while *held <= 55 {
            let Some(&byte) = data.get(*next) else {
                break;
            };
            *cache |= u64::from(byte) << (56 - *held);
            *next += 1;
            *held += 8;
        }
    }
}

#[cfg(test)]
mod tests;
