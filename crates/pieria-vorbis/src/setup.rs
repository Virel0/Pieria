//! The setup header (Vorbis I, 4.2.4): codebooks, time domain transforms (placeholders), floors,
//! residues, mappings and modes, each checked against the others as it's read.

use pieria_core::{Error, Limits};

use crate::bits::{Bits, ilog};
use crate::codebook::Codebook;
use crate::floor::{Floor, read_floor};
use crate::residue::Residue;

/// A mapping (Vorbis I, 4.2.4, mapping type 0): which channels are coupled, and which floor and
/// residue each submap uses.
#[derive(Debug, Clone)]
pub(crate) struct Mapping {
    /// Coupled pairs, as (magnitude, angle) channels, in the order they were coded.
    pub(crate) coupling: Vec<(usize, usize)>,
    /// Each channel's submap.
    pub(crate) mux: Vec<usize>,
    /// Each submap's floor and residue.
    pub(crate) submaps: Vec<(usize, usize)>,
}

/// A mode: its block size and mapping.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Mode {
    /// Whether it uses the long block size.
    pub(crate) long: bool,
    pub(crate) mapping: usize,
}

/// Everything the setup header says.
#[derive(Debug, Clone)]
pub(crate) struct Setup {
    pub(crate) codebooks: Vec<Codebook>,
    pub(crate) floors: Vec<Floor>,
    pub(crate) residues: Vec<Residue>,
    pub(crate) mappings: Vec<Mapping>,
    pub(crate) modes: Vec<Mode>,
}

impl Setup {
    /// Reads a setup header packet for a stream of `channels` channels.
    pub(crate) fn read(packet: &[u8], channels: usize, limits: &Limits) -> Result<Self, Error> {
        let body = packet
            .strip_prefix(b"\x05vorbis")
            .ok_or(invalid("a Vorbis setup header without its signature"))?;
        let mut b = Bits::new(body);
        let count = b.read(8).ok_or(short())? as usize + 1;
        let mut codebooks = Vec::with_capacity(count);
        for _ in 0..count {
            codebooks.push(Codebook::read(&mut b, limits)?);
        }
        let times = b.read(6).ok_or(short())? + 1;
        for _ in 0..times {
            if b.read(16).ok_or(short())? != 0 {
                return Err(invalid("a Vorbis time domain transform other than 0"));
            }
        }
        let count = b.read(6).ok_or(short())? + 1;
        let mut floors = Vec::with_capacity(count as usize);
        for _ in 0..count {
            floors.push(read_floor(&mut b, &codebooks)?);
        }
        let count = b.read(6).ok_or(short())? + 1;
        let mut residues = Vec::with_capacity(count as usize);
        for _ in 0..count {
            residues.push(Residue::read(&mut b, &codebooks)?);
        }
        let count = b.read(6).ok_or(short())? + 1;
        let mut mappings = Vec::with_capacity(count as usize);
        for _ in 0..count {
            mappings.push(mapping(&mut b, channels, floors.len(), residues.len())?);
        }
        let count = b.read(6).ok_or(short())? + 1;
        let mut modes = Vec::with_capacity(count as usize);
        for _ in 0..count {
            let long = b.flag().ok_or(short())?;
            let window = b.read(16).ok_or(short())?;
            let transform = b.read(16).ok_or(short())?;
            let mapping = b.read(8).ok_or(short())? as usize;
            if window != 0 || transform != 0 {
                return Err(invalid(
                    "a Vorbis mode with a window or transform other than 0",
                ));
            }
            if mapping >= mappings.len() {
                return Err(invalid("a Vorbis mode naming a mapping that isn't there"));
            }
            modes.push(Mode { long, mapping });
        }
        if !b.flag().ok_or(short())? {
            return Err(invalid("a Vorbis setup header without its framing bit"));
        }
        Ok(Self {
            codebooks,
            floors,
            residues,
            mappings,
            modes,
        })
    }
}

/// Reads a mapping of type 0 for `channels` channels.
fn mapping(
    b: &mut Bits<'_>,
    channels: usize,
    floors: usize,
    residues: usize,
) -> Result<Mapping, Error> {
    if b.read(16).ok_or(short())? != 0 {
        return Err(invalid("a Vorbis mapping type other than 0"));
    }
    let submaps = if b.flag().ok_or(short())? {
        b.read(4).ok_or(short())? as usize + 1
    } else {
        1
    };
    let mut coupling = Vec::new();
    if b.flag().ok_or(short())? {
        let steps = b.read(8).ok_or(short())? + 1;
        let width = ilog(channels.saturating_sub(1) as u32);
        for _ in 0..steps {
            let magnitude = b.read(width).ok_or(short())? as usize;
            let angle = b.read(width).ok_or(short())? as usize;
            if magnitude == angle || magnitude >= channels || angle >= channels {
                return Err(invalid(
                    "a Vorbis coupling step of channels that can't pair",
                ));
            }
            coupling.push((magnitude, angle));
        }
    }
    if b.read(2).ok_or(short())? != 0 {
        return Err(invalid("a Vorbis mapping's reserved field set"));
    }
    let mut mux = vec![0; channels];
    if submaps > 1 {
        for slot in &mut mux {
            *slot = b.read(4).ok_or(short())? as usize;
            if *slot >= submaps {
                return Err(invalid("a Vorbis channel in a submap that isn't there"));
            }
        }
    }
    let mut maps = Vec::with_capacity(submaps);
    for _ in 0..submaps {
        b.read(8).ok_or(short())?;
        let floor = b.read(8).ok_or(short())? as usize;
        let residue = b.read(8).ok_or(short())? as usize;
        if floor >= floors || residue >= residues {
            return Err(invalid(
                "a Vorbis submap naming a floor or residue that isn't there",
            ));
        }
        maps.push((floor, residue));
    }
    Ok(Mapping {
        coupling,
        mux,
        submaps: maps,
    })
}

/// The header ended early.
pub(crate) fn short() -> Error {
    Error::Truncated { at: 0 }
}

/// A rule of Vorbis I broken.
pub(crate) fn invalid(what: &'static str) -> Error {
    Error::Invalid { at: 0, what }
}
