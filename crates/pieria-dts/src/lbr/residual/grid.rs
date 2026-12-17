//! Grid 1 (table 9-23) as ffmpeg's decoder reads it (`docs/observations/dts-lbr.md`): each
//! band's scale factors, the grid 3 averages and the first pair's stereo part.

use pieria_core::Error;

use super::super::bits::Clamped;
use super::stereo::StereoGrid;
use super::tables::{AVERAGE, CHANGE, DISTANCE, FIRST, LEVELS};
use super::{AVERAGED, AVERAGES, BANDS, LOW, NEEDED, VALUES};

/// Grid 1 as read: each band's 8 values, then the grid 3 averages less 16, all kept as bytes
/// (modulo 256), as ffmpeg's decoder keeps them.
pub(super) struct Grid {
    bands: [[u8; VALUES]; BANDS],
    averages: [u8; AVERAGES],
    /// The stereo part, where the bands and averages were read whole.
    pub(super) stereo: Option<StereoGrid>,
}

impl Grid {
    /// The level of subband `subband` at grid 1 value `t`: its band's value, or between two
    /// bands' values [`LEVELS`] weighs, less its grid 3 average from subband 4 on, modulo 256.
    pub(super) fn level(&self, subband: usize, t: usize) -> u8 {
        let value = |b: u8| -> u32 {
            let v = self.bands.get(usize::from(b)).and_then(|v| v.get(t));
            u32::from(v.copied().unwrap_or(0))
        };
        let Some(&(a, b, w)) = subband.checked_sub(LOW).and_then(|i| LEVELS.get(i)) else {
            return 0;
        };
        let w = u32::from(w);
        let level = ((128 - w) * value(a) + w * value(b)) >> 7;
        let average = subband
            .checked_sub(AVERAGED)
            .and_then(|i| self.averages.get(i))
            .copied()
            .unwrap_or(0);
        (level as u8).wrapping_sub(average)
    }
}

/// Reads a grid 1 chunk (table 9-29) of `len` bytes, the first of `data`, as ffmpeg's decoder
/// does (`docs/observations/dts-lbr.md`). Its bands' reading stops where fewer than [`NEEDED`]
/// bits are left before a value, or at a distance past a band's eighth value: the values read
/// stay and the rest, the averages included, are 0. The averages are read to the end, on into
/// the bytes after the chunk as [`Clamped`] reads them.
pub(super) fn read_grid(data: &[u8], len: usize) -> Grid {
    let mut grid = Grid::silent();
    let _ = read_into(&mut Clamped::new(data, len), &mut grid);
    grid
}

impl Grid {
    /// Every level 0, no averages and no stereo part: the grid ffmpeg's decoder takes in a frame
    /// without a grid 1 chunk for the first pair, whose noise is its floor.
    pub(super) fn silent() -> Self {
        Self {
            bands: [[0; VALUES]; BANDS],
            averages: [0; AVERAGES],
            stereo: None,
        }
    }
}

/// [`read_grid`]'s reading: each band as [`read_band`] reads it, then the averages.
fn read_into(r: &mut Clamped<'_>, grid: &mut Grid) -> Result<(), Error> {
    for band in &mut grid.bands {
        read_band(r, band)?;
    }
    for average in &mut grid.averages {
        *average = (r.code(&AVERAGE)? as u8).wrapping_sub(16);
    }
    if r.left() >= 8 {
        grid.stereo = Some(StereoGrid::read(r)?);
    }
    Ok(())
}

/// Reads a band of scale factors (table 9-29) into `band`: a first value, then pairs of a
/// distance and a change until its eighth value, the values between taking their share of the
/// change, truncated. Each code is read only while [`NEEDED`] bits or more are left; a distance
/// past the eighth value is an error, the values read so far kept.
pub(super) fn read_band(r: &mut Clamped<'_>, band: &mut [u8; VALUES]) -> Result<(), Error> {
    let broken = Error::Invalid {
        at: 0,
        what: "a DTS LBR grid 1 band past its eighth value",
    };
    let short = Error::Truncated { at: 0 };
    let value_of = |r: &mut Clamped<'_>, table: &[(u8, u8)]| {
        if r.left() < NEEDED {
            return Err(short.clone());
        }
        r.code(table)
    };
    let mut value = value_of(r, &FIRST)? as i32;
    if let Some(first) = band.first_mut() {
        *first = value as u8;
    }
    let mut at = 0;
    while at < VALUES - 1 {
        let distance = value_of(r, &DISTANCE)? as usize + 1;
        let code = value_of(r, &CHANGE)? as i32;
        let change = if code & 1 == 1 {
            (code + 1) / 2
        } else {
            -(code / 2)
        };
        if at + distance >= VALUES {
            return Err(broken);
        }
        for k in 1..=distance {
            if let Some(v) = band.get_mut(at + k) {
                *v = (value + change * k as i32 / distance as i32) as u8;
            }
        }
        value += change;
        at += distance;
    }
    Ok(())
}
