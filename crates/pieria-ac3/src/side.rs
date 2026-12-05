//! An audio block's side information (ETSI TS 102 366, 4.3.3, as far as the mantissas): block
//! switch and dither flags, dynamic range, coupling, rematrixing, exponents and the bit
//! allocation's parameters, read into the frame's [`State`]. What 6.10.2 lists as impossible in
//! a valid stream is refused, so no block decodes from values it never received.

use pieria_core::Error;

use crate::allocation::Delta;
use crate::bits::Bits;
use crate::exponents::{self, channel_groups, group_size};
use crate::state::{CPL, Coupling, LFE, MAX_FULL, State};

/// Where a block sits and what its frame holds.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Context {
    /// The block's number in its frame, 0 to 5.
    pub(crate) block: usize,
    pub(crate) acmod: u8,
    /// How many full-bandwidth channels.
    pub(crate) full: usize,
    pub(crate) lfe: bool,
    pub(crate) fscod: u8,
}

/// Reads a block's side information, up to its mantissas, into `s`.
pub(crate) fn parse(r: &mut Bits<'_>, s: &mut State, cx: &Context) -> Result<(), Error> {
    let full = cx.full.min(MAX_FULL);
    for short in s.short.iter_mut().take(full) {
        *short = r.flag()?;
    }
    for dither in s.dither.iter_mut().take(full) {
        *dither = r.flag()?;
    }
    dynamic_range(r, s, cx)?;
    let before = s.coupling.clone();
    coupling_strategy(r, &mut s.coupling, cx)?;
    let newly = s.coupling.in_use && (cx.block == 0 || !before.in_use);
    if s.coupling.in_use {
        coordinates(r, &mut s.coupling, &before, newly, cx)?;
    }
    if cx.acmod == 2 {
        rematrixing(r, s, cx)?;
    }
    exponent_sets(r, s, &before, newly, cx)?;
    allocation_params(r, s, newly, cx)?;
    delta_allocation(r, s, cx)?;
    if r.flag()? {
        let len = r.read(9)? as usize;
        r.skip(8 * len)?; // skipfld
    }
    Ok(())
}

/// `dynrng`, and `dynrng2` in dual mono; a block 0 without them has a gain of 1.
pub(crate) fn dynamic_range(r: &mut Bits<'_>, s: &mut State, cx: &Context) -> Result<(), Error> {
    for dynrng in s.dynrng.iter_mut().take(if cx.acmod == 0 { 2 } else { 1 }) {
        if r.flag()? {
            *dynrng = r.byte(8)?;
        } else if cx.block == 0 {
            *dynrng = 0;
        }
    }
    Ok(())
}

/// `cplstre` and the coupling strategy.
fn coupling_strategy(r: &mut Bits<'_>, c: &mut Coupling, cx: &Context) -> Result<(), Error> {
    if !r.flag()? {
        return if cx.block == 0 {
            Err(invalid(r, "block 0 without a coupling strategy"))
        } else {
            Ok(())
        };
    }
    c.in_use = r.flag()?;
    if !c.in_use {
        c.channels = [false; MAX_FULL];
        c.phase_in_use = false;
        return Ok(());
    }
    for ch in c.channels.iter_mut().take(cx.full) {
        *ch = r.flag()?;
    }
    c.phase_in_use = cx.acmod == 2 && r.flag()?;
    c.begin = r.read(4)? as usize;
    c.end = r.read(4)? as usize + 3;
    if c.begin >= c.end {
        return Err(invalid(r, "coupling that ends before it begins"));
    }
    for strc in c.structure.iter_mut().take(c.end).skip(c.begin + 1) {
        *strc = r.flag()?;
    }
    c.group_bands();
    if c.channels.iter().filter(|&&on| on).count() < 2 {
        return Err(invalid(r, "coupling with fewer than two channels"));
    }
    Ok(())
}

/// Each coupled channel's coordinates, and the phase flags (6.4.3).
fn coordinates(
    r: &mut Bits<'_>,
    c: &mut Coupling,
    before: &Coupling,
    newly: bool,
    cx: &Context,
) -> Result<(), Error> {
    let mut sent = [false; MAX_FULL];
    for ch in 0..cx.full.min(MAX_FULL) {
        if !c.channels.get(ch).copied().unwrap_or(false) {
            continue;
        }
        let was = before.channels.get(ch).copied().unwrap_or(false);
        if !r.flag()? {
            if newly || !was {
                return Err(invalid(r, "a channel joins coupling without coordinates"));
            }
            continue;
        }
        if let Some(s) = sent.get_mut(ch) {
            *s = true;
        }
        channel_coordinates(r, c, ch)?;
    }
    phase_flags(r, c, sent)
}

/// One channel's `mstrcplco` and coordinates (6.4.3).
pub(crate) fn channel_coordinates(
    r: &mut Bits<'_>,
    c: &mut Coupling,
    ch: usize,
) -> Result<(), Error> {
    let master = 3 * r.read(2)? as i32;
    let coordinates = c.coordinates.get_mut(ch).map(|c| c.as_mut_slice());
    for slot in coordinates.unwrap_or_default().iter_mut().take(c.bands) {
        let exponent = r.read(4)? as i32;
        let mantissa = r.read(4)? as f32;
        let value = if exponent == 15 {
            mantissa / 16.0
        } else {
            (mantissa + 16.0) / 32.0
        };
        // 6.4.3's factor of 8, folded into the exponent.
        *slot = value * 2f32.powi(3 - exponent - master);
    }
    Ok(())
}

/// The phase flags, in 2/0 mode when either channel has new coordinates (`sent`).
pub(crate) fn phase_flags(
    r: &mut Bits<'_>,
    c: &mut Coupling,
    sent: [bool; MAX_FULL],
) -> Result<(), Error> {
    if c.phase_in_use && (sent[0] || sent[1]) {
        for phase in c.phase.iter_mut().take(c.bands) {
            *phase = r.flag()?;
        }
    } else if !c.phase_in_use {
        c.phase = Default::default();
    }
    Ok(())
}

/// `rematstr` and the rematrixing flags, in 2/0 mode (4.4.3.19, table 4.10).
fn rematrixing(r: &mut Bits<'_>, s: &mut State, cx: &Context) -> Result<(), Error> {
    if !r.flag()? {
        return if cx.block == 0 {
            Err(invalid(r, "block 0 without rematrixing flags"))
        } else {
            Ok(())
        };
    }
    let c = &s.coupling;
    let bands = match (c.in_use, c.begin) {
        (false, _) | (true, 3..) => 4,
        (true, 1..=2) => 3,
        (true, 0) => 2,
    };
    rematrix_flags(r, s, bands)
}

/// The first `bands` rematrixing flags; the others are cleared.
pub(crate) fn rematrix_flags(r: &mut Bits<'_>, s: &mut State, bands: usize) -> Result<(), Error> {
    for (i, flag) in s.rematrix.iter_mut().enumerate() {
        *flag = i < bands && r.flag()?;
    }
    Ok(())
}

/// The exponent strategies, bandwidths and exponents of every channel (4.3.3, 6.1.3).
fn exponent_sets(
    r: &mut Bits<'_>,
    s: &mut State,
    before: &Coupling,
    newly: bool,
    cx: &Context,
) -> Result<(), Error> {
    let mut st = Strategies {
        cpl: if s.coupling.in_use { r.byte(2)? } else { 0 },
        ..Strategies::default()
    };
    for ch in st.channels.iter_mut().take(cx.full) {
        *ch = r.byte(2)?;
    }
    st.lfe = cx.lfe && r.flag()?;
    exponents(r, s, before, newly, cx, &st)
}

/// A block's exponent strategies (table 6.4's codes, 0 for reuse), and where channels using
/// spectral extension end.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Strategies {
    pub(crate) cpl: u8,
    pub(crate) channels: [u8; MAX_FULL],
    /// Whether the LFE channel has new exponents.
    pub(crate) lfe: bool,
    /// The first bin spectral extension makes for each channel that uses it, where its
    /// exponents end.
    pub(crate) extension: [Option<usize>; MAX_FULL],
}

/// The bandwidths and exponents of every channel, from the strategies (4.3.3, 6.1.3).
pub(crate) fn exponents(
    r: &mut Bits<'_>,
    s: &mut State,
    before: &Coupling,
    newly: bool,
    cx: &Context,
    st: &Strategies,
) -> Result<(), Error> {
    let c = &s.coupling;
    let (cpl_strategy, strategies, lfe_strategy) = (st.cpl, st.channels, st.lfe);
    let (cpl_start, cpl_end) = c.bins();
    let mut ends = [0usize; MAX_FULL];
    for ((end, &strategy), ch) in ends.iter_mut().zip(&strategies).zip(0..cx.full) {
        let coupled = c.in_use && c.channels.get(ch).copied().unwrap_or(false);
        let previous = s.sets.get(ch).map_or(0, |set| set.end);
        let extension = st.extension.get(ch).copied().flatten();
        *end = if coupled {
            cpl_start
        } else if let Some(start) = extension {
            start
        } else if strategy != 0 {
            let code = r.read(6)? as usize;
            if code > 60 {
                return Err(invalid(r, "a channel bandwidth code past 60"));
            }
            37 + 3 * (code + 12)
        } else {
            previous
        };
        if strategy == 0 && (cx.block == 0 || *end != previous) {
            return Err(invalid(r, "exponents reused where there are none to reuse"));
        }
    }
    if c.in_use {
        let moved = c.begin != before.begin || c.end != before.end;
        let set = s.sets.get_mut(CPL).ok_or(invalid(r, "no coupling set"))?;
        match group_size(cpl_strategy) {
            Some(size) => {
                let absolute = r.byte(4)? << 1;
                let groups = (cpl_end - cpl_start) / (3 * size);
                let out = set.exponents.get_mut(cpl_start..).unwrap_or_default();
                exponents::decode(r, absolute, groups, size, out)?;
                (set.start, set.end, set.stale) = (cpl_start, cpl_end, true);
            }
            None if newly || moved => {
                return Err(invalid(r, "coupling exponents reused where there are none"));
            }
            None => {}
        }
    }
    for ((set, &strategy), &end) in s.sets.iter_mut().zip(&strategies).zip(&ends).take(cx.full) {
        if let Some(size) = group_size(strategy) {
            let absolute = r.byte(4)?;
            channel_exponents(r, set, absolute, channel_groups(end, size), size)?;
            r.skip(2)?; // gainrng
            set.end = end;
        }
    }
    if cx.lfe {
        let set = s.sets.get_mut(LFE).ok_or(invalid(r, "no LFE set"))?;
        if lfe_strategy {
            let absolute = r.byte(4)?;
            channel_exponents(r, set, absolute, 2, 1)?;
            set.end = 7;
        } else if cx.block == 0 {
            return Err(invalid(r, "block 0 without LFE exponents"));
        }
    }
    Ok(())
}

/// A full-bandwidth or LFE channel's exponents: the absolute one for bin 0, then the groups.
pub(crate) fn channel_exponents(
    r: &mut Bits<'_>,
    set: &mut crate::state::Set,
    absolute: u8,
    groups: usize,
    size: usize,
) -> Result<(), Error> {
    let (first, rest) = set.exponents.split_at_mut(1);
    first.fill(absolute);
    exponents::decode(r, absolute, groups, size, rest)?;
    set.start = 0;
    set.stale = true;
    Ok(())
}

/// The bit allocation's parameters, SNR offsets and coupling leaks (4.3.3).
fn allocation_params(
    r: &mut Bits<'_>,
    s: &mut State,
    newly: bool,
    cx: &Context,
) -> Result<(), Error> {
    if r.flag()? {
        let mut codes = [0u8; 5];
        for (code, bits) in codes.iter_mut().zip([2, 2, 2, 2, 3]) {
            *code = r.byte(bits)?;
        }
        s.params = crate::allocation::Params::new(codes, cx.fscod);
        s.sets.iter_mut().for_each(|set| set.stale = true);
    } else if cx.block == 0 {
        return Err(invalid(r, "block 0 without bit allocation parameters"));
    }
    if r.flag()? {
        s.coarse_snr = r.byte(6)?;
        let order = [CPL, 0, 1, 2, 3, 4, LFE]
            .into_iter()
            .filter(|&set| match set {
                CPL => s.coupling.in_use,
                LFE => cx.lfe,
                ch => ch < cx.full,
            });
        for index in order {
            let set = s.sets.get_mut(index).ok_or(invalid(r, "no such set"))?;
            set.fine_snr = r.byte(4)?;
            set.fast_gain = r.byte(3)?;
        }
        s.sets.iter_mut().for_each(|set| set.stale = true);
    } else if cx.block == 0 {
        return Err(invalid(r, "block 0 without SNR offsets"));
    }
    if s.coupling.in_use {
        if r.flag()? {
            let (fast, slow) = (i32::from(r.byte(3)?), i32::from(r.byte(3)?));
            s.coupling.leak = ((fast << 8) + 768, (slow << 8) + 768);
            if let Some(set) = s.sets.get_mut(CPL) {
                set.stale = true;
            }
        } else if newly {
            return Err(invalid(r, "coupling starts without its leak values"));
        }
    }
    Ok(())
}

/// Delta bit allocation (4.3.3, 6.2.2.6): for the coupling channel and each full-bandwidth
/// channel, keep what was sent before, take new segments, or have none.
pub(crate) fn delta_allocation(r: &mut Bits<'_>, s: &mut State, cx: &Context) -> Result<(), Error> {
    if !r.flag()? {
        return Ok(());
    }
    // The coupling channel's code first, then each full-bandwidth channel's.
    let mut modes = [None::<u32>; 6];
    for (i, mode) in modes.iter_mut().enumerate() {
        let present = if i == 0 {
            s.coupling.in_use
        } else {
            i - 1 < cx.full
        };
        if present {
            *mode = Some(r.read(2)?);
        }
    }
    for (i, mode) in modes.iter().enumerate() {
        let Some(mode) = *mode else { continue };
        let index = if i == 0 { CPL } else { i - 1 };
        let set = s.sets.get_mut(index).ok_or(invalid(r, "no such set"))?;
        match mode {
            1 => set.delta = segments(r)?,
            2 => set.delta = Delta::default(),
            3 => return Err(invalid(r, "a reserved delta bit allocation code")),
            _ => {}
        }
        set.stale = true;
    }
    Ok(())
}

/// A channel's delta bit allocation segments.
fn segments(r: &mut Bits<'_>) -> Result<Delta, Error> {
    let mut delta = Delta {
        segments: r.read(3)? as usize + 1,
        ..Delta::default()
    };
    let fields = delta
        .offset
        .iter_mut()
        .zip(&mut delta.len)
        .zip(&mut delta.ba);
    for ((offset, len), ba) in fields.take(delta.segments) {
        (*offset, *len, *ba) = (r.byte(5)?, r.byte(4)?, r.byte(3)?);
    }
    Ok(delta)
}

pub(crate) fn invalid(r: &Bits<'_>, what: &'static str) -> Error {
    Error::Invalid { at: r.at(), what }
}
