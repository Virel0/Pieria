//! An E-AC-3 audio block's side information (ETSI TS 102 366, E.1.2.4), as far as the
//! mantissas, read into the frame's [`State`]. What AC-3's blocks send in every block, E-AC-3
//! may send once per frame (in the audio frame, [`Audfrm`]) or leave at a default; the rest is
//! AC-3's syntax, read by the same code.

use pieria_core::Error;

use super::bsi::Audfrm;
use super::ecpl::Ecpl;
use super::spx::Spx;
use crate::allocation::Params;
use crate::bits::Bits;
use crate::side::{self, Context, Strategies, invalid};
use crate::state::{CPL, LFE, MAX_FULL, SETS, SUB_BANDS, State};

/// Table E.1.12: the coupling band structure a frame starts with.
const DEFAULT_STRUCTURE: [bool; SUB_BANDS] = [
    false, false, false, false, false, false, false, false, true, false, true, true, false, true,
    true, true, true, true,
];

/// What E-AC-3 carries from one block of a frame to the next beyond AC-3's [`State`]: the
/// "first" states of E.1.2.3, which say when coordinates and leak values must be sent.
#[derive(Debug, Clone)]
pub(crate) struct Extra {
    /// `firstcplcos` of each channel.
    pub(crate) first_coordinates: [bool; MAX_FULL],
    /// `firstcplleak`.
    pub(crate) first_leak: bool,
    /// Whether a block of the frame has used coupling, after which a block without a band
    /// structure reuses the last one rather than the default.
    pub(crate) coupled: bool,
    /// Spectral extension and enhanced coupling.
    pub(crate) spx: Spx,
    pub(crate) ecpl: Ecpl,
}

impl Default for Extra {
    fn default() -> Self {
        Self {
            first_coordinates: [true; MAX_FULL],
            first_leak: true,
            coupled: false,
            spx: Spx::default(),
            ecpl: Ecpl::default(),
        }
    }
}

/// Reads a block's side information, up to its mantissas, into `s`.
pub(crate) fn parse(
    r: &mut Bits<'_>,
    s: &mut State,
    x: &mut Extra,
    f: &Audfrm,
    cx: &Context,
) -> Result<(), Error> {
    let full = cx.full.min(MAX_FULL);
    let blk = cx.block;
    for short in s.short.iter_mut().take(full) {
        *short = f.block_switch && r.flag()?;
    }
    for dither in s.dither.iter_mut().take(full) {
        *dither = !f.dither_flags || r.flag()?;
    }
    side::dynamic_range(r, s, cx)?;
    x.spx.strategy(r, cx)?;
    x.spx.coordinates(r, cx)?;
    let before = s.coupling.clone();
    let in_use = f.cpl_in_use.get(blk).copied().unwrap_or(false);
    if f.cpl_strategy.get(blk).copied().unwrap_or(false) {
        coupling_strategy(r, s, x, in_use, cx)?;
    }
    s.coupling.in_use = in_use;
    let newly = in_use && (blk == 0 || !before.in_use);
    if in_use {
        coordinates(r, s, x, cx)?;
    }
    if cx.acmod == 2 && (blk == 0 || r.flag()?) {
        // E.2.3.2.
        let bands = match (in_use, s.coupling.begin) {
            (true, _) if s.coupling.enhanced.is_some() => x.ecpl.rematrix_bands(),
            (true, 0) => 2,
            (true, 1..=2) => 3,
            (true, _) => 4,
            (false, _) if x.spx.in_use && x.spx.begf < 2 => 3,
            (false, _) => 4,
        };
        side::rematrix_flags(r, s, bands)?;
    }
    let st = Strategies {
        cpl: if in_use {
            f.cpl_exponents.get(blk).copied().unwrap_or(0)
        } else {
            0
        },
        channels: f.exponents.get(blk).copied().unwrap_or_default(),
        lfe: cx.lfe && f.lfe_exponents.get(blk).copied().unwrap_or(false),
        extension: std::array::from_fn(|ch| x.spx.has(ch).then(|| x.spx.begin_bin())),
    };
    side::exponents(r, s, &before, newly, cx, &st)?;
    allocation(r, s, f, cx)?;
    if in_use {
        leak(r, s, x)?;
    }
    if f.delta {
        side::delta_allocation(r, s, cx)?;
    }
    if f.skip && r.flag()? {
        let len = r.read(9)? as usize;
        r.skip(8 * len)?; // skipfld
    }
    Ok(())
}

/// The coupling strategy, in a block whose `cplstre` is set.
fn coupling_strategy(
    r: &mut Bits<'_>,
    s: &mut State,
    x: &mut Extra,
    in_use: bool,
    cx: &Context,
) -> Result<(), Error> {
    let c = &mut s.coupling;
    if !in_use {
        c.channels = [false; MAX_FULL];
        c.phase_in_use = false;
        x.first_coordinates = [true; MAX_FULL];
        x.first_leak = true;
        return Ok(());
    }
    let enhanced = r.flag()?;
    for (ch, slot) in c.channels.iter_mut().enumerate() {
        *slot = ch < cx.full && (cx.acmod == 2 || r.flag()?);
    }
    c.enhanced = None;
    if enhanced {
        c.phase_in_use = false;
        x.ecpl.strategy(r, c, &x.spx)?;
        return enough_channels(r, c);
    }
    c.phase_in_use = cx.acmod == 2 && r.flag()?;
    c.begin = r.read(4)? as usize;
    // With spectral extension, coupling ends where it begins (E.2.3.1): `cplendf` is
    // `spxbegf` − 2, or 2 · `spxbegf` − 7, and can be as low as −2.
    c.end = match (x.spx.in_use, x.spx.begf) {
        (false, _) => r.read(4)? as usize + 3,
        (true, begf @ 0..6) => begf + 1,
        (true, begf) => 2 * begf - 4,
    };
    if c.begin >= c.end {
        return Err(invalid(r, "coupling that ends before it begins"));
    }
    if r.flag()? {
        for strc in c.structure.iter_mut().take(c.end).skip(c.begin + 1) {
            *strc = r.flag()?;
        }
    } else if !x.coupled {
        c.structure = DEFAULT_STRUCTURE;
    }
    c.group_bands();
    x.coupled = true;
    enough_channels(r, c)
}

/// Coupling needs two channels or more.
fn enough_channels(r: &Bits<'_>, c: &crate::state::Coupling) -> Result<(), Error> {
    if c.channels.iter().filter(|&&on| on).count() < 2 {
        return Err(invalid(r, "coupling with fewer than two channels"));
    }
    Ok(())
}

/// Each coupled channel's coordinates where the block has them, and the phase flags (6.4.3);
/// a channel's first block in coupling always has them.
fn coordinates(r: &mut Bits<'_>, s: &mut State, x: &mut Extra, cx: &Context) -> Result<(), Error> {
    let c = &mut s.coupling;
    if c.enhanced.is_some() {
        return x.ecpl.coordinates(r, c, &mut x.first_coordinates, cx);
    }
    let mut sent = [false; MAX_FULL];
    for ch in 0..cx.full.min(MAX_FULL) {
        let first = x.first_coordinates.get_mut(ch);
        if !c.channels.get(ch).copied().unwrap_or(false) {
            if let Some(first) = first {
                *first = true;
            }
            continue;
        }
        let new = match first {
            Some(first) if *first => {
                *first = false;
                true
            }
            _ => r.flag()?,
        };
        if new {
            side::channel_coordinates(r, c, ch)?;
            if let Some(s) = sent.get_mut(ch) {
                *s = true;
            }
        }
    }
    side::phase_flags(r, c, sent)
}

/// The bit allocation's parameters, SNR offsets and fast gains, each sent in the block, once
/// for the frame or left at its default (E.1.2.4).
fn allocation(r: &mut Bits<'_>, s: &mut State, f: &Audfrm, cx: &Context) -> Result<(), Error> {
    let blk = cx.block;
    let mut stale = false;
    if f.allocation {
        if r.flag()? {
            let mut codes = [0u8; 5];
            for (code, bits) in codes.iter_mut().zip([2, 2, 2, 2, 3]) {
                *code = r.byte(bits)?;
            }
            s.params = Params::new(codes, cx.fscod);
            stale = true;
        } else if blk == 0 {
            return Err(invalid(r, "block 0 without bit allocation parameters"));
        }
    } else if blk == 0 {
        s.params = Params::new([2, 1, 1, 2, 7], cx.fscod);
        stale = true;
    }
    let active = |set: usize, s: &State| match set {
        CPL => s.coupling.in_use,
        LFE => cx.lfe,
        ch => ch < cx.full,
    };
    if f.snr_strategy == 0 {
        if blk == 0 {
            s.coarse_snr = f.frame_snr.0;
            s.sets
                .iter_mut()
                .for_each(|set| set.fine_snr = f.frame_snr.1);
            stale = true;
        }
    } else if blk == 0 || r.flag()? {
        s.coarse_snr = r.byte(6)?;
        if f.snr_strategy == 1 {
            let fine = r.byte(4)?;
            s.sets.iter_mut().for_each(|set| set.fine_snr = fine);
        } else {
            for i in [CPL, 0, 1, 2, 3, 4, LFE] {
                if active(i, s)
                    && let Some(set) = s.sets.get_mut(i)
                {
                    set.fine_snr = r.byte(4)?;
                }
            }
        }
        stale = true;
    }
    let mut gains = [4u8; SETS];
    if f.fast_gain && r.flag()? {
        for i in [CPL, 0, 1, 2, 3, 4, LFE] {
            if active(i, s)
                && let Some(gain) = gains.get_mut(i)
            {
                *gain = r.byte(3)?;
            }
        }
    }
    for (set, gain) in s.sets.iter_mut().zip(gains) {
        stale |= set.fast_gain != gain;
        set.fast_gain = gain;
    }
    if f.stream_type == 0 && r.flag()? {
        r.skip(10)?; // convsnroffst
    }
    if stale {
        s.sets.iter_mut().for_each(|set| set.stale = true);
    }
    Ok(())
}

/// The coupling channel's leak values, always sent in the first block using coupling.
fn leak(r: &mut Bits<'_>, s: &mut State, x: &mut Extra) -> Result<(), Error> {
    let new = if x.first_leak {
        x.first_leak = false;
        true
    } else {
        r.flag()?
    };
    if new {
        let (fast, slow) = (i32::from(r.byte(3)?), i32::from(r.byte(3)?));
        s.coupling.leak = ((fast << 8) + 768, (slow << 8) + 768);
        if let Some(set) = s.sets.get_mut(CPL) {
            set.stale = true;
        }
    }
    Ok(())
}
