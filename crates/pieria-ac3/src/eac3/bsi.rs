//! An E-AC-3 sync frame's header (ETSI TS 102 366, E.1.2.2) and audio frame (E.1.2.3). The
//! fields that size and place the frame come from `pieria_headers::eac3`; this reads on to the
//! first audio block, keeping what decoding uses and stepping over the metadata for mixing, for
//! information and for converting to AC-3.

use pieria_core::Error;
use pieria_headers::eac3::Eac3Frame;

use crate::bits::Bits;
use crate::bsi::Header;
use crate::layout::Layout;
use crate::state::{CPL, LFE, MAX_FULL, SETS};

/// The most audio blocks in a frame.
pub(crate) const MAX_BLOCKS: usize = 6;

/// Table E.1.9: each frame exponent strategy's exponent strategy in each block, 0 for reuse,
/// then 1 to 3 for D15, D25 and D45.
const FRAME_STRATEGIES: [[u8; MAX_BLOCKS]; 32] = [
    [1, 0, 0, 0, 0, 0],
    [1, 0, 0, 0, 0, 3],
    [1, 0, 0, 0, 2, 0],
    [1, 0, 0, 0, 3, 3],
    [2, 0, 0, 2, 0, 0],
    [2, 0, 0, 2, 0, 3],
    [2, 0, 0, 3, 2, 0],
    [2, 0, 0, 3, 3, 3],
    [2, 0, 1, 0, 0, 0],
    [2, 0, 2, 0, 0, 3],
    [2, 0, 2, 0, 2, 0],
    [2, 0, 2, 0, 3, 3],
    [2, 0, 3, 2, 0, 0],
    [2, 0, 3, 2, 0, 3],
    [2, 0, 3, 3, 2, 0],
    [2, 0, 3, 3, 3, 3],
    [3, 1, 0, 0, 0, 0],
    [3, 1, 0, 0, 0, 3],
    [3, 2, 0, 0, 2, 0],
    [3, 2, 0, 0, 3, 3],
    [3, 2, 0, 2, 0, 0],
    [3, 2, 0, 2, 0, 3],
    [3, 2, 0, 3, 2, 0],
    [3, 2, 0, 3, 3, 3],
    [3, 3, 1, 0, 0, 0],
    [3, 3, 2, 0, 0, 3],
    [3, 3, 2, 0, 2, 0],
    [3, 3, 2, 0, 3, 3],
    [3, 3, 3, 2, 0, 0],
    [3, 3, 3, 2, 0, 3],
    [3, 3, 3, 3, 2, 0],
    [3, 3, 3, 3, 3, 3],
];

/// What the audio frame says about all its blocks.
#[derive(Debug, Clone, Default)]
pub(crate) struct Audfrm {
    /// 0 an independent substream, 1 a dependent one, 2 one converted from AC-3.
    pub(crate) stream_type: u8,
    /// Audio blocks in the frame: 1, 2, 3 or 6.
    pub(crate) blocks: usize,
    /// `ahte`: whether any channel uses the adaptive hybrid transform; and which do, by set
    /// (`chahtinu`, `cplahtinu` and `lfeahtinu`).
    pub(crate) aht: bool,
    pub(crate) aht_sets: [bool; SETS],
    /// `snroffststr`, 0 to 2.
    pub(crate) snr_strategy: u8,
    /// `blkswe`, `dithflage`, `bamode`, `frmfgaincode`, `dbaflde` and `skipflde`: whether the
    /// blocks carry block switch flags, dither flags, bit allocation parameters, fast gain codes,
    /// delta bit allocation and skip fields.
    pub(crate) block_switch: bool,
    pub(crate) dither_flags: bool,
    pub(crate) allocation: bool,
    pub(crate) fast_gain: bool,
    pub(crate) delta: bool,
    pub(crate) skip: bool,
    /// `spxattencod` of each channel with spectral extension attenuation.
    pub(crate) spx_attenuation: [Option<u8>; MAX_FULL],
    /// `cplstre` and `cplinu` of each block.
    pub(crate) cpl_strategy: [bool; MAX_BLOCKS],
    pub(crate) cpl_in_use: [bool; MAX_BLOCKS],
    /// The exponent strategy of the coupling channel and each full-bandwidth channel in each
    /// block, 0 to 3, and whether the LFE channel has new exponents.
    pub(crate) cpl_exponents: [u8; MAX_BLOCKS],
    pub(crate) exponents: [[u8; MAX_FULL]; MAX_BLOCKS],
    pub(crate) lfe_exponents: [bool; MAX_BLOCKS],
    /// `frmcsnroffst` and `frmfsnroffst`.
    pub(crate) frame_snr: (u8, u8),
}

/// Reads the header and audio frame of the E-AC-3 frame `frame` describes, at the start of `r`,
/// leaving `r` at its first audio block. The bit allocation's hearing threshold is picked by
/// `fscod`, or at a reduced rate by `fscod2` (`docs/observations/eac3-decoding.md`).
pub(crate) fn parse(frame: &Eac3Frame, r: &mut Bits<'_>) -> Result<(Header, Audfrm), Error> {
    r.skip(16 + 2 + 3 + 11)?; // syncword, strmtyp, substreamid, frmsiz
    let mut fscod = r.byte(2)?;
    let reduced = fscod == 3;
    if reduced {
        fscod = r.byte(2)?; // fscod2
    } else {
        r.skip(2)?; // numblkscod, as `frame.blocks`
    }
    r.skip(3 + 1 + 5)?; // acmod, lfeon and bsid, as `frame`
    let acmod = frame.acmod;
    let mut dialnorm = [0u8; 2];
    let mut compr = [None; 2];
    for (d, c) in dialnorm
        .iter_mut()
        .zip(&mut compr)
        .take(if acmod == 0 { 2 } else { 1 })
    {
        *d = r.byte(5)?;
        if r.flag()? {
            *c = Some(r.byte(8)?);
        }
    }
    if frame.stream_type == 1 && r.flag()? {
        r.skip(16)?; // chanmap, as `frame.chanmap`
    }
    if r.flag()? {
        mixing_metadata(r, frame)?;
    }
    if r.flag()? {
        informational_metadata(r, acmod, reduced)?;
    }
    if frame.stream_type == 0 && frame.blocks != 6 {
        r.skip(1)?; // convsync
    }
    if frame.stream_type == 2 && (frame.blocks == 6 || r.flag()?) {
        r.skip(6)?; // frmsizecod
    }
    if r.flag()? {
        let len = usize::from(r.byte(6)?) + 1;
        r.skip(8 * len)?; // addbsi
    }
    let header = Header {
        size: frame.size,
        sample_rate: frame.sample_rate,
        fscod,
        layout: Layout {
            acmod,
            lfe: frame.lfe,
        },
        dialnorm,
        compr,
    };
    let audfrm = audio_frame(r, frame)?;
    Ok((header, audfrm))
}

/// Steps over the mixing metadata (the fields `mixmdate` announces).
fn mixing_metadata(r: &mut Bits<'_>, frame: &Eac3Frame) -> Result<(), Error> {
    let acmod = frame.acmod;
    if acmod > 2 {
        r.skip(2)?; // dmixmod
    }
    if acmod & 1 != 0 && acmod > 2 {
        r.skip(6)?; // ltrtcmixlev, lorocmixlev
    }
    if acmod & 4 != 0 {
        r.skip(6)?; // ltrtsurmixlev, lorosurmixlev
    }
    if frame.lfe {
        skip_if(r, 5)?; // lfemixlevcod
    }
    if frame.stream_type != 0 {
        return Ok(());
    }
    skip_if(r, 6)?; // pgmscl
    if acmod == 0 {
        skip_if(r, 6)?; // pgmscl2
    }
    skip_if(r, 6)?; // extpgmscl
    match r.read(2)? {
        1 => r.skip(5)?,  // premixcmpsel, drcsrc, premixcmpscl
        2 => r.skip(12)?, // mixdata
        // mixdeflen: the mixing data that follows, fill bits included, is 2 to 33 bytes
        // (E.1.3.1.22).
        3 => {
            let len = r.read(5)? as usize;
            r.skip(8 * (len + 2))?;
        }
        _ => {}
    }
    if acmod < 2 {
        skip_if(r, 14)?; // panmean, paninfo
        if acmod == 0 {
            skip_if(r, 14)?; // panmean2, paninfo2
        }
    }
    if r.flag()? {
        // frmmixcfginfoe
        if frame.blocks == 1 {
            r.skip(5)?;
        } else {
            for _ in 0..frame.blocks {
                skip_if(r, 5)?; // blkmixcfginfo
            }
        }
    }
    Ok(())
}

/// Steps over the informational metadata (the fields `infomdate` announces).
fn informational_metadata(r: &mut Bits<'_>, acmod: u8, reduced: bool) -> Result<(), Error> {
    r.skip(3 + 1 + 1)?; // bsmod, copyrightb, origbs
    if acmod == 2 {
        r.skip(2 + 2)?; // dsurmod, dheadphonmod
    }
    if acmod >= 6 {
        r.skip(2)?; // dsurexmod
    }
    skip_if(r, 5 + 2 + 1)?; // mixlevel, roomtyp, adconvtyp
    if acmod == 0 {
        skip_if(r, 5 + 2 + 1)?;
    }
    if !reduced {
        r.skip(1)?; // sourcefscod
    }
    Ok(())
}

/// Reads the audio frame (E.1.2.3).
fn audio_frame(r: &mut Bits<'_>, frame: &Eac3Frame) -> Result<Audfrm, Error> {
    let blocks = usize::from(frame.blocks).clamp(1, MAX_BLOCKS);
    let six = blocks == MAX_BLOCKS;
    let full = Layout {
        acmod: frame.acmod,
        lfe: false,
    }
    .full_bandwidth();
    let mut f = Audfrm {
        stream_type: frame.stream_type,
        blocks,
        ..Audfrm::default()
    };
    let frame_strategy = !(six && !r.flag()?); // expstre
    f.aht = six && r.flag()?;
    f.snr_strategy = r.byte(2)?;
    if f.snr_strategy == 3 {
        return Err(invalid(r, "a reserved SNR offset strategy"));
    }
    let transient = r.flag()?;
    f.block_switch = r.flag()?;
    f.dither_flags = r.flag()?;
    f.allocation = r.flag()?;
    f.fast_gain = r.flag()?;
    f.delta = r.flag()?;
    f.skip = r.flag()?;
    let attenuation = r.flag()?;
    if frame.acmod > 1 {
        let mut in_use = r.flag()?;
        for (blk, (strategy, used)) in f.cpl_strategy.iter_mut().zip(&mut f.cpl_in_use).enumerate()
        {
            *strategy = blk == 0 || (blk < blocks && r.flag()?);
            if *strategy && blk > 0 {
                in_use = r.flag()?;
            }
            *used = blk < blocks && in_use;
        }
    }
    exponent_strategies(r, &mut f, frame_strategy, full)?;
    if frame.lfe {
        for lfe in f.lfe_exponents.iter_mut().take(blocks) {
            *lfe = r.flag()?;
        }
    }
    if frame.stream_type == 0 && (six || r.flag()?) {
        r.skip(5 * full)?; // convexpstr
    }
    if f.aht {
        aht_in_use(r, &mut f, full, frame.lfe)?;
    }
    if f.snr_strategy == 0 {
        f.frame_snr = (r.byte(6)?, r.byte(4)?);
    }
    if transient {
        // Transient pre-noise processing: data for an optional step after the transform,
        // whose windows E.2.7 leaves open; not applied.
        for _ in 0..full {
            if r.flag()? {
                r.skip(10 + 8)?; // transprocloc, transproclen
            }
        }
    }
    if attenuation {
        for code in f.spx_attenuation.iter_mut().take(full) {
            if r.flag()? {
                *code = Some(r.byte(5)?);
            }
        }
    }
    if blocks > 1 && r.flag()? {
        // blkstrtinfo: (blocks − 1) × (4 + ceiling(log2(words))) bits.
        let words = frame.size / 2;
        let log = usize::BITS - words.saturating_sub(1).leading_zeros();
        r.skip((blocks - 1) * (4 + log as usize))?;
    }
    Ok(f)
}

/// Which channels use the adaptive hybrid transform: those whose exponents come once in the
/// frame may (E.2.4.2's `nchregs`, `ncplregs` and `nlferegs`), the coupling channel only if
/// coupling is in use in every block.
fn aht_in_use(r: &mut Bits<'_>, f: &mut Audfrm, full: usize, lfe: bool) -> Result<(), Error> {
    let cpl_blocks = f.cpl_in_use.iter().filter(|&&c| c).count();
    let cpl_regions = (0..MAX_BLOCKS)
        .filter(|&b| {
            f.cpl_strategy.get(b).copied().unwrap_or(false)
                || f.cpl_exponents.get(b).is_some_and(|&s| s != 0)
        })
        .count();
    if let Some(cpl) = f.aht_sets.get_mut(CPL) {
        *cpl = cpl_blocks == MAX_BLOCKS && cpl_regions == 1 && r.flag()?;
    }
    for ch in 0..full {
        let regions = f
            .exponents
            .iter()
            .filter(|row| row.get(ch).is_some_and(|&s| s != 0));
        let once = regions.count() == 1;
        if let Some(aht) = f.aht_sets.get_mut(ch) {
            *aht = once && r.flag()?;
        }
    }
    if lfe {
        let once = f.lfe_exponents.iter().filter(|&&e| e).count() == 1;
        if let Some(aht) = f.aht_sets.get_mut(LFE) {
            *aht = once && r.flag()?;
        }
    }
    Ok(())
}

/// The coupling and full-bandwidth channels' exponent strategies in every block, sent for each
/// block or as one code per channel for the frame (table E.1.9).
fn exponent_strategies(
    r: &mut Bits<'_>,
    f: &mut Audfrm,
    each_block: bool,
    full: usize,
) -> Result<(), Error> {
    if each_block {
        for blk in 0..f.blocks {
            if f.cpl_in_use.get(blk).copied().unwrap_or(false)
                && let Some(s) = f.cpl_exponents.get_mut(blk)
            {
                *s = r.byte(2)?;
            }
            if let Some(row) = f.exponents.get_mut(blk) {
                for s in row.iter_mut().take(full) {
                    *s = r.byte(2)?;
                }
            }
        }
        return Ok(());
    }
    let strategies = |code: u8| {
        FRAME_STRATEGIES
            .get(usize::from(code))
            .copied()
            .unwrap_or_default()
    };
    if f.cpl_in_use.iter().any(|&c| c) {
        f.cpl_exponents = strategies(r.byte(5)?);
    }
    for ch in 0..full {
        let column = strategies(r.byte(5)?);
        for (row, s) in f.exponents.iter_mut().zip(column) {
            if let Some(slot) = row.get_mut(ch) {
                *slot = s;
            }
        }
    }
    Ok(())
}

/// Reads a flag and, if it's set, steps over the `n` bits it announces.
fn skip_if(r: &mut Bits<'_>, n: usize) -> Result<(), Error> {
    if r.flag()? {
        r.skip(n)?;
    }
    Ok(())
}

fn invalid(r: &Bits<'_>, what: &'static str) -> Error {
    Error::Invalid { at: r.at(), what }
}

#[cfg(test)]
mod tests;
