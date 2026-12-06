//! The parametric bit allocation of ETSI TS 102 366, 6.2.2: from a channel's exponents and the
//! model's parameters, how many bits each of its mantissas takes (its bit allocation pointer).
//! Encoder and decoder must agree to the bit, so it runs in integers exactly as the
//! specification's pseudo code does, one channel at a time ("vertical execution").

use crate::tables::{
    BAND_OF_BIN, BAND_START, BANDS, DB_PER_BIT, FAST_DECAY, FLOOR, HEARING, LOG_ADD, SLOW_DECAY,
    SLOW_GAIN,
};

/// The bins a channel can have, rounded up.
pub(crate) const BINS: usize = 256;

/// The model's parameters shared by all channels of a block (6.2.2.1).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Params {
    pub(crate) slow_decay: i32,
    pub(crate) fast_decay: i32,
    pub(crate) slow_gain: i32,
    pub(crate) knee: i32,
    pub(crate) floor: i32,
    /// The sample rate code, which picks the hearing threshold.
    pub(crate) fscod: usize,
}

impl Params {
    /// The parameters `sdcycod`, `fdcycod`, `sgaincod`, `dbpbcod` and `floorcod` stand for, at
    /// sample rate code `fscod`.
    pub(crate) fn new(codes: [u8; 5], fscod: u8) -> Self {
        let pick = |table: &[i32], code: u8| table.get(usize::from(code)).copied().unwrap_or(0);
        let [sdcy, fdcy, sgain, dbpb, floor] = codes;
        Self {
            slow_decay: pick(&SLOW_DECAY, sdcy),
            fast_decay: pick(&FAST_DECAY, fdcy),
            slow_gain: pick(&SLOW_GAIN, sgain),
            knee: pick(&DB_PER_BIT, dbpb),
            floor: pick(&FLOOR, floor),
            fscod: usize::from(fscod),
        }
    }
}

/// Delta bit allocation for one channel (6.2.2.6): up to eight segments of bands whose masking
/// curve moves by a multiple of 6 dB.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Delta {
    /// How many segments are in use; 0 for no delta bit allocation.
    pub(crate) segments: usize,
    /// Each segment's `deltoffst`, `deltlen` and `deltba`.
    pub(crate) offset: [u8; 8],
    pub(crate) len: [u8; 8],
    pub(crate) ba: [u8; 8],
}

/// One channel's input to the model.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Channel<'a> {
    pub(crate) exponents: &'a [u8; BINS],
    /// The channel's first bin and the bin after its last.
    pub(crate) start: usize,
    pub(crate) end: usize,
    /// The channel's fast gain and SNR offset, from its codes.
    pub(crate) fast_gain: i32,
    pub(crate) snr_offset: i32,
    /// The coupling channel's fast and slow leak to start from; `None` for other channels.
    pub(crate) leak: Option<(i32, i32)>,
    pub(crate) delta: &'a Delta,
}

/// Why an allocation can't be made.
pub(crate) const DELTA_PAST_BANDS: &str = "delta bit allocation past the last band";

/// Computes the bit allocation pointers of `ch`'s bins into `bap`; bins outside the channel's
/// range are left as they are.
#[cfg(test)]
pub(crate) fn allocate(
    p: &Params,
    ch: &Channel<'_>,
    bap: &mut [u8; BINS],
) -> Result<(), &'static str> {
    allocate_with(p, ch, &crate::tables::BAP, bap)
}

/// The bit allocation pointers of `ch`'s bins, into `bap`, through `table` from address to
/// pointer: table 6.16's (`tables::BAP`), or E-AC-3's
/// high-efficiency pointers (table E.2.1) for channels that use the adaptive hybrid transform
/// (E.2.4.3.1).
pub(crate) fn allocate_with(
    p: &Params,
    ch: &Channel<'_>,
    table: &[u8; 64],
    bap: &mut [u8; BINS],
) -> Result<(), &'static str> {
    let curve = curve(p, ch)?;
    pointers(&curve, p.floor, ch.snr_offset, table, bap);
    Ok(())
}

/// A channel's power spectral density and masking curve before the SNR offset is taken off:
/// all of 6.2.2 that doesn't depend on the offset, so an encoder can try many offsets on one
/// curve.
#[derive(Debug, Clone)]
pub(crate) struct Curve {
    /// Each bin's power spectral density.
    pub(crate) psd: [i32; BINS],
    /// Each band's masking curve, delta bit allocation applied.
    pub(crate) mask: [i32; BANDS],
    /// The channel's first bin and the bin after its last.
    pub(crate) start: usize,
    pub(crate) end: usize,
}

/// The curve of `ch` (6.2.2.2 to 6.2.2.6); `ch.snr_offset` isn't used.
pub(crate) fn curve(p: &Params, ch: &Channel<'_>) -> Result<Curve, &'static str> {
    let end = ch.end.min(BAND_OF_BIN.len());
    let start = ch.start;
    let mut curve = Curve {
        psd: [0; BINS],
        mask: [0; BANDS],
        start,
        end,
    };
    if start >= end {
        return Ok(curve);
    }
    let psd = &mut curve.psd;
    let bins = psd.get_mut(start..end).unwrap_or_default();
    for (p, &e) in bins
        .iter_mut()
        .zip(ch.exponents.get(start..).unwrap_or_default())
    {
        *p = 3072 - (i32::from(e) << 7);
    }
    let first = band_of(start);
    let last = band_of(end - 1) + 1;
    let mut band_psd = [0i32; BANDS + 1];
    for band in first..last {
        let (lo, hi) = band_range(band, start, end);
        let mut values = psd.get(lo..hi).unwrap_or_default().iter().copied();
        if let (Some(slot), Some(head)) = (band_psd.get_mut(band), values.next()) {
            *slot = values.fold(head, log_add);
        }
    }
    let mut mask = excitation(p, ch, &band_psd, first, last);
    for band in first..last {
        let level = band_psd.get(band).copied().unwrap_or(0);
        let hearing = HEARING
            .get(p.fscod)
            .and_then(|h| h.get(band))
            .copied()
            .unwrap_or(0);
        if let Some(m) = mask.get_mut(band) {
            if level < p.knee {
                *m += (p.knee - level) >> 2;
            }
            *m = (*m).max(hearing);
        }
    }
    apply_delta(ch.delta, &mut mask)?;
    curve.mask = mask;
    Ok(curve)
}

/// The bit allocation pointers of `curve`'s bins at `snr_offset` above the masking floor
/// `floor` (6.2.2.7), through `table`, into `bap`.
pub(crate) fn pointers(
    curve: &Curve,
    floor: i32,
    snr_offset: i32,
    table: &[u8; 64],
    bap: &mut [u8; BINS],
) {
    let (start, end) = (curve.start, curve.end);
    if start >= end {
        return;
    }
    for band in band_of(start)..band_of(end - 1) + 1 {
        let m = curve.mask.get(band).copied().unwrap_or(0) - snr_offset - floor;
        let m = (m.max(0) & 0x1fe0) + floor;
        let (lo, hi) = band_range(band, start, end);
        let out = bap.get_mut(lo..hi).unwrap_or_default();
        for (b, &v) in out
            .iter_mut()
            .zip(curve.psd.get(lo..hi).unwrap_or_default())
        {
            let address = ((v - m) >> 5).clamp(0, 63);
            *b = table.get(address as usize).copied().unwrap_or(0);
        }
    }
}

/// Calls `each` with the address in the bit allocation pointer table of each of `curve`'s bins
/// at `snr_offset` above the floor `floor`: what [`pointers`] looks up, for a caller that wants
/// to count rather than keep the pointers.
#[inline]
pub(crate) fn addresses(curve: &Curve, floor: i32, snr_offset: i32, mut each: impl FnMut(usize)) {
    let (start, end) = (curve.start, curve.end);
    if start >= end {
        return;
    }
    for band in band_of(start)..band_of(end - 1) + 1 {
        let m = curve.mask.get(band).copied().unwrap_or(0) - snr_offset - floor;
        let m = (m.max(0) & 0x1fe0) + floor;
        let (lo, hi) = band_range(band, start, end);
        for &v in curve.psd.get(lo..hi).unwrap_or_default() {
            each(((v - m) >> 5).clamp(0, 63) as usize);
        }
    }
}

/// The excitation function (6.2.2.4) of the bands from `first` to before `last`.
fn excitation(
    p: &Params,
    ch: &Channel<'_>,
    psd: &[i32; BANDS + 1],
    first: usize,
    last: usize,
) -> [i32; BANDS] {
    let at = |band: usize| psd.get(band).copied().unwrap_or(0);
    let mut excite = [0i32; BANDS];
    let mut set = |band: usize, value: i32| {
        if let Some(e) = excite.get_mut(band) {
            *e = value;
        }
    };
    let (mut fast, mut slow) = ch.leak.unwrap_or((0, 0));
    let mut begin = first;
    if first == 0 {
        // The low-frequency compensation; an LFE channel, whose bands end at 7, skips it for its
        // last band, whose neighbour isn't there.
        let lfe = last == 7;
        let mut lowcomp = low_compensation(0, at(0), at(1), 0);
        set(0, at(0) - ch.fast_gain - lowcomp);
        lowcomp = low_compensation(lowcomp, at(1), at(2), 1);
        set(1, at(1) - ch.fast_gain - lowcomp);
        begin = 7;
        for band in 2..7 {
            let edge = lfe && band == 6;
            if !edge {
                lowcomp = low_compensation(lowcomp, at(band), at(band + 1), band);
            }
            fast = at(band) - ch.fast_gain;
            slow = at(band) - p.slow_gain;
            set(band, fast - lowcomp);
            if !edge && at(band) <= at(band + 1) {
                begin = band + 1;
                break;
            }
        }
        for band in begin..last.min(22) {
            if !(lfe && band == 6) {
                lowcomp = low_compensation(lowcomp, at(band), at(band + 1), band);
            }
            fast = (fast - p.fast_decay).max(at(band) - ch.fast_gain);
            slow = (slow - p.slow_decay).max(at(band) - p.slow_gain);
            set(band, (fast - lowcomp).max(slow));
        }
        begin = 22;
    }
    for band in begin..last {
        fast = (fast - p.fast_decay).max(at(band) - ch.fast_gain);
        slow = (slow - p.slow_decay).max(at(band) - p.slow_gain);
        set(band, fast.max(slow));
    }
    excite
}

/// `calc_lowcomp` of 6.2.2.4.
fn low_compensation(a: i32, b0: i32, b1: i32, band: usize) -> i32 {
    if band < 20 {
        if b0 + 256 == b1 {
            return if band < 7 { 384 } else { 320 };
        }
        if b0 > b1 {
            return (a - 64).max(0);
        }
        a
    } else {
        (a - 128).max(0)
    }
}

/// Moves the masking curve as `delta` says (6.2.2.6).
fn apply_delta(delta: &Delta, mask: &mut [i32; BANDS]) -> Result<(), &'static str> {
    let mut band = 0usize;
    let segments = delta.offset.iter().zip(&delta.len).zip(&delta.ba);
    for ((&offset, &len), &ba) in segments.take(delta.segments) {
        band += usize::from(offset);
        let step = if ba >= 4 {
            i32::from(ba) - 3
        } else {
            i32::from(ba) - 4
        };
        for _ in 0..len {
            *mask.get_mut(band).ok_or(DELTA_PAST_BANDS)? += step << 7;
            band += 1;
        }
    }
    Ok(())
}

/// The band `bin` lies in.
fn band_of(bin: usize) -> usize {
    usize::from(BAND_OF_BIN.get(bin).copied().unwrap_or(0))
}

/// The bins of `band` within `start` to `end`.
fn band_range(band: usize, start: usize, end: usize) -> (usize, usize) {
    let edge = |b: usize| usize::from(BAND_START.get(b).copied().unwrap_or(0));
    (edge(band).max(start), edge(band + 1).min(end))
}

/// Adds two log powers (6.2.2.3).
fn log_add(a: i32, b: i32) -> i32 {
    let c = a - b;
    let address = (c.unsigned_abs() >> 1).min(255) as usize;
    let add = LOG_ADD.get(address).copied().unwrap_or(0);
    if c >= 0 { a + add } else { b + add }
}

#[cfg(test)]
mod tests;
