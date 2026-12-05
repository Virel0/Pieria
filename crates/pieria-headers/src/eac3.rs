//! E-AC-3: the sync frame's header (ETSI TS 102 366 v1.4.1, E.1.2.1 and E.1.2.2), the `dec3`
//! box MP4 carries (annex F.6), and Dolby Atmos's signalling in both: the joint object coding
//! (JOC) extension of ETSI TS 103 420 v1.2.1 (8.3 and C.3).
//!
//! A program is an independent substream and the dependent substreams after it, which add or
//! replace channels; [`program`] puts one together from consecutive frames.

use pieria_bits::BitReader;
use pieria_core::Error;

use crate::ac3::{SyncFrame, field, location, locations, parse_syncframe, sample_rate};
use crate::invalid;

/// What an E-AC-3 sync frame's header says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Eac3Frame {
    /// 0 an independent substream, 1 a dependent one, 2 independent and converted from AC-3.
    pub stream_type: u8,
    /// Which substream of its type this is, 0 to 7.
    pub substream_id: u8,
    /// The frame's size in bytes.
    pub size: usize,
    /// Samples per second.
    pub sample_rate: u32,
    /// Audio blocks of 256 samples per frame: 1, 2, 3 or 6.
    pub blocks: u8,
    /// The audio coding mode, as in AC-3.
    pub acmod: u8,
    /// Whether there is a low-frequency effects channel.
    pub lfe: bool,
    /// The bit stream identification, 11 to 16.
    pub bsid: u8,
    /// The service type, as in AC-3 (table 4.2), from the informational metadata; 0, main
    /// audio, when the frame has none or the header wasn't read that far.
    pub bsmod: u8,
    /// A dependent substream's custom channel map, if it has one, as a
    /// [`location`](crate::ac3::location) mask.
    pub chanmap: Option<u16>,
    /// Dolby Atmos: the JOC extension's complexity index, the number of objects, if the frame
    /// signals the extension.
    pub joc: Option<u8>,
    /// Whether the header was read as far as its additional information, where [`joc`] is
    /// signalled. It isn't when the mixing metadata takes its variable-length form, whose end
    /// this reader doesn't work out: the specification leaves its fill bits ambiguous.
    ///
    /// [`joc`]: Eac3Frame::joc
    pub additional_info_read: bool,
}

impl Eac3Frame {
    /// The channel locations, as a [`location`](crate::ac3::location) mask: the custom channel
    /// map if there is one, else the audio coding mode's.
    pub fn locations(&self) -> u16 {
        self.chanmap
            .unwrap_or_else(|| locations(self.acmod, self.lfe))
    }

    /// The frame's bit rate in bits per second.
    pub fn bit_rate(&self) -> u64 {
        let bits = u64::try_from(self.size)
            .unwrap_or(u64::MAX)
            .saturating_mul(8);
        bits.saturating_mul(u64::from(self.sample_rate)) / (u64::from(self.blocks) * 256)
    }

    fn independent(&self) -> bool {
        self.stream_type != 1
    }
}

/// What a `dec3` box holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Eac3Config {
    /// The whole stream's data rate in kbit/s, its maximum if variable.
    pub data_rate: u16,
    /// The independent substreams, one per program.
    pub substreams: Vec<Eac3Substream>,
    /// Dolby Atmos: the JOC extension's complexity index, if the box signals the extension.
    pub joc: Option<u8>,
}

/// One independent substream in a `dec3` box.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Eac3Substream {
    /// Samples per second.
    pub sample_rate: u32,
    /// As in the stream.
    pub bsid: u8,
    /// Whether it's an associated service, rather than a main one.
    pub asvc: bool,
    /// The service type, as in AC-3.
    pub bsmod: u8,
    /// As in the stream.
    pub acmod: u8,
    /// As in the stream.
    pub lfe: bool,
    /// How many dependent substreams go with it.
    pub dependents: u8,
    /// The channel locations its dependents add beyond 5.1, as `chan_loc` (table F.6.1), if it
    /// has dependents.
    pub chan_loc: Option<u16>,
}

impl Eac3Substream {
    /// The channel locations of the substream and its dependents, as a
    /// [`location`](crate::ac3::location) mask.
    pub fn locations(&self) -> u16 {
        // chan_loc's bits 0 to 7, lowest first, are the custom channel map's bits 5 to 12,
        // and its bit 8 is LFE2.
        let extra = self.chan_loc.unwrap_or(0);
        let mapped = (0..8)
            .filter(|i| extra & (1 << i) != 0)
            .fold(0u16, |m, i| m | (location::LC_RC >> i));
        let lfe2 = if extra & 0x100 != 0 {
            location::LFE2
        } else {
            0
        };
        locations(self.acmod, self.lfe) | mapped | lfe2
    }
}

/// One program put together from an independent substream and its dependents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Eac3Program {
    /// Samples per second.
    pub sample_rate: u32,
    /// The channel locations of all its substreams, as a [`location`](crate::ac3::location)
    /// mask.
    pub locations: u16,
    /// How many dependent substreams it has.
    pub dependents: u8,
    /// Dolby Atmos: the JOC extension's complexity index, if any of its frames signals it.
    pub joc: Option<u8>,
    /// Whether every frame was read as far as where JOC is signalled.
    pub additional_info_read: bool,
}

/// Reads an E-AC-3 sync frame's header (E.1.2.2).
pub(crate) fn parse_eac3_frame(data: &[u8]) -> Result<Eac3Frame, Error> {
    let mut r = BitReader::new(data);
    r.skip_bits(16)?; // syncword
    let stream_type = field(&mut r, 2)?;
    if stream_type == 3 {
        return Err(Error::Unsupported {
            at: 2,
            what: "an E-AC-3 stream type the specification reserves",
        });
    }
    let substream_id = field(&mut r, 3)?;
    let words = r.read_bits(11)? + 1;
    let fscod = field(&mut r, 2)?;
    // fscod 3 announces a reduced rate, half of one of the others, in `fscod2` (ETSI TS 102 366
    // v1.2.1, E.1.3.1.5), always with six blocks; v1.4.1 calls the code reserved.
    let (sample_rate, numblkscod) = if fscod == 3 {
        (half_rate(field(&mut r, 2)?)?, 3)
    } else {
        (sample_rate(fscod)?, field(&mut r, 2)?)
    };
    let mut f = Eac3Frame {
        stream_type,
        substream_id,
        size: usize::try_from(words * 2).unwrap_or(usize::MAX),
        sample_rate,
        blocks: [1, 2, 3, 6]
            .get(usize::from(numblkscod))
            .copied()
            .unwrap_or(6),
        acmod: field(&mut r, 3)?,
        lfe: r.read_bit()?,
        bsid: field(&mut r, 5)?,
        bsmod: 0,
        chanmap: None,
        joc: None,
        additional_info_read: false,
    };
    r.skip_bits(5)?; // dialnorm
    skip_if(&mut r, 8)?; // compr
    if f.acmod == 0 {
        r.skip_bits(5)?; // dialnorm2
        skip_if(&mut r, 8)?; // compr2
    }
    if stream_type == 1 && r.read_bit()? {
        f.chanmap = Some(u16::try_from(r.read_bits(16)?).unwrap_or(0));
    }
    if r.read_bit()? && !mixing_metadata(&mut r, &f, numblkscod)? {
        return Ok(f);
    }
    if r.read_bit()? {
        f.bsmod = informational_metadata(&mut r, f.acmod, fscod)?;
    }
    if stream_type == 0 && numblkscod != 3 {
        r.skip_bits(1)?; // convsync
    }
    if stream_type == 2 && (numblkscod == 3 || r.read_bit()?) {
        r.skip_bits(6)?; // frmsizecod
    }
    f.additional_info_read = true;
    if r.read_bit()? {
        let bytes = r.read_bits(6)? + 1;
        // ETSI TS 103 420, 8.3.1: 7 reserved bits, flag_ec3_extension_type_a, then
        // complexity_index_type_a.
        if bytes >= 2 {
            r.skip_bits(7)?;
            let flag = r.read_bit()?;
            let complexity = field(&mut r, 8)?;
            f.joc = flag.then_some(complexity);
        }
    }
    Ok(f)
}

/// Steps over the mixing metadata (`mixmdate`'s block), returning false if it can't tell where
/// it ends: the variable-length mixing data.
fn mixing_metadata(r: &mut BitReader<'_>, f: &Eac3Frame, numblkscod: u8) -> Result<bool, Error> {
    let acmod = f.acmod;
    if acmod > 2 {
        r.skip_bits(2)?; // dmixmod
    }
    if acmod & 1 != 0 && acmod > 2 {
        r.skip_bits(6)?; // centre mix levels
    }
    if acmod & 4 != 0 {
        r.skip_bits(6)?; // surround mix levels
    }
    if f.lfe {
        skip_if(r, 5)?; // lfemixlevcod
    }
    if f.stream_type != 0 {
        return Ok(true);
    }
    skip_if(r, 6)?; // pgmscl
    if acmod == 0 {
        skip_if(r, 6)?; // pgmscl2
    }
    skip_if(r, 6)?; // extpgmscl
    match field(r, 2)? {
        1 => r.skip_bits(5)?, // premixcmpsel, drcsrc, premixcmpscl
        2 => r.skip_bits(12)?,
        3 => return Ok(false),
        _ => {}
    }
    if acmod < 2 {
        skip_if(r, 14)?; // panmean, paninfo
        if acmod == 0 {
            skip_if(r, 14)?; // panmean2, paninfo2
        }
    }
    if r.read_bit()? {
        if numblkscod == 0 {
            r.skip_bits(5)?;
        } else {
            for _ in 0..f.blocks {
                skip_if(r, 5)?; // blkmixcfginfo
            }
        }
    }
    Ok(true)
}

/// Steps over the informational metadata (`infomdate`'s block), returning its service type.
fn informational_metadata(r: &mut BitReader<'_>, acmod: u8, fscod: u8) -> Result<u8, Error> {
    let bsmod = field(r, 3)?;
    r.skip_bits(1 + 1)?; // copyrightb, origbs
    if acmod == 2 {
        r.skip_bits(4)?; // dsurmod, dheadphonmod
    }
    if acmod >= 6 {
        r.skip_bits(2)?; // dsurexmod
    }
    skip_if(r, 8)?; // mixlevel, roomtyp, adconvtyp
    if acmod == 0 {
        skip_if(r, 8)?;
    }
    if fscod < 3 {
        r.skip_bits(1)?; // sourcefscod
    }
    Ok(bsmod)
}

/// The reduced sample rate `fscod2` stands for (ETSI TS 102 366 v1.2.1, table E.4).
pub fn half_rate(fscod2: u8) -> Result<u32, Error> {
    match fscod2 {
        0 => Ok(24_000),
        1 => Ok(22_050),
        2 => Ok(16_000),
        _ => Err(Error::Unsupported {
            at: 2,
            what: "an E-AC-3 reduced sample rate code the specification reserves",
        }),
    }
}

/// Reads a `dec3` box's body (F.6, with ETSI TS 103 420's extension in C.3).
pub fn parse_dec3(data: &[u8]) -> Result<Eac3Config, Error> {
    let mut r = BitReader::new(data);
    let data_rate = u16::try_from(r.read_bits(13)?).unwrap_or(0);
    let count = field(&mut r, 3)? + 1;
    let mut substreams = Vec::with_capacity(usize::from(count));
    for _ in 0..count {
        let sample_rate = sample_rate(field(&mut r, 2)?)?;
        let bsid = field(&mut r, 5)?;
        r.skip_bits(1)?;
        let asvc = r.read_bit()?;
        let (bsmod, acmod, lfe) = (field(&mut r, 3)?, field(&mut r, 3)?, r.read_bit()?);
        r.skip_bits(3)?;
        let dependents = field(&mut r, 4)?;
        let chan_loc = if dependents > 0 {
            Some(u16::try_from(r.read_bits(9)?).unwrap_or(0))
        } else {
            r.skip_bits(1)?;
            None
        };
        substreams.push(Eac3Substream {
            sample_rate,
            bsid,
            asvc,
            bsmod,
            acmod,
            lfe,
            dependents,
            chan_loc,
        });
    }
    let mut joc = None;
    if r.bits_left() >= 16 {
        r.skip_bits(7)?;
        let flag = r.read_bit()?;
        let complexity = field(&mut r, 8)?;
        joc = flag.then_some(complexity);
    }
    Ok(Eac3Config {
        data_rate,
        substreams,
        joc,
    })
}

/// Puts together the program whose independent substream starts `data`, from the dependent
/// frames that follow it up to the next independent one or the end of `data`. An AC-3 frame
/// counts as independent substream 0 (E.1.3.1.2), as Blu-ray discs carry E-AC-3: an AC-3 frame,
/// then the dependent substreams that add to it.
pub fn program(data: &[u8]) -> Result<Eac3Program, Error> {
    let (mut p, first_size) = match parse_syncframe(data)? {
        SyncFrame::Ac3(f) => (
            Eac3Program {
                sample_rate: f.sample_rate,
                locations: f.locations(),
                dependents: 0,
                joc: None,
                additional_info_read: true,
            },
            f.size,
        ),
        SyncFrame::Eac3(f) if f.independent() => (
            Eac3Program {
                sample_rate: f.sample_rate,
                locations: f.locations(),
                dependents: 0,
                joc: f.joc,
                additional_info_read: f.additional_info_read,
            },
            f.size,
        ),
        SyncFrame::Eac3(_) => {
            return Err(invalid(
                "an E-AC-3 program starting with a dependent substream",
            ));
        }
    };
    let mut pos = first_size;
    while let Some(rest) = data.get(pos..).filter(|r| !r.is_empty()) {
        let f = match parse_syncframe(rest)? {
            SyncFrame::Eac3(f) if !f.independent() => f,
            _ => break,
        };
        p.locations |= f.locations();
        p.dependents = p.dependents.saturating_add(1);
        p.joc = f.joc.or(p.joc);
        p.additional_info_read &= f.additional_info_read;
        pos = pos.saturating_add(f.size);
    }
    Ok(p)
}

/// Reads a flag and, if it's set, steps over the `n` bits it announces.
fn skip_if(r: &mut BitReader<'_>, n: u64) -> Result<(), Error> {
    if r.read_bit()? {
        r.skip_bits(n)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
