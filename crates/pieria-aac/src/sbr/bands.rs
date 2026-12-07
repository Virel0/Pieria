//! SBR's frequency bands: where its range starts and stops in QMF subbands (64ths of the output
//! rate), the master table of band edges, the high- and low-resolution tables envelopes use,
//! and the noise floor bands, as `docs/observations/aac-sbr-bands.md` measured them.

use pieria_core::Error;

use crate::tables::{
    SBR_ALTER_WARP, SBR_BANDS_PER_OCTAVE, SBR_MAX_FIRST, SBR_MAX_SUBBANDS,
    SBR_NOISE_BANDS_PER_OCTAVE, SBR_START, SBR_STOP, SBR_TWO_REGIONS,
};

/// The most edges a table can have: one per QMF subband and the last.
pub const MAX_EDGES: usize = 65;

/// The header fields that set SBR's bands (`docs/observations/aac-sbr.md`, "The header").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BandSettings {
    /// Where SBR's range starts, 0 to 15, read with the core's rate.
    pub start: u8,
    /// Where it stops, 0 to 15: 0 to 13 read with the core's rate, 14 and 15 two and three
    /// times the start.
    pub stop: u8,
    /// How many of the master table's first bands are left to the core, 0 to 7.
    pub crossover: u8,
    /// The frequency scale, 0 to 3: bands of even width, or 12, 10 or 8 bands an octave.
    pub frequency_scale: u8,
    /// The alter scale: bands of two subbands with frequency scale 0, wider bands above an
    /// octave's span otherwise.
    pub alter_scale: bool,
    /// The noise bands field, 0 to 3: noise floor bands an octave.
    pub noise_bands: u8,
}

/// A table of band edges, in QMF subbands, rising.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Edges {
    edges: [u8; MAX_EDGES],
    len: usize,
}

impl Edges {
    const EMPTY: Self = Self {
        edges: [0; MAX_EDGES],
        len: 0,
    };

    fn push(&mut self, edge: u8) {
        if let Some(e) = self.edges.get_mut(self.len) {
            *e = edge;
            self.len += 1;
        }
    }

    fn as_slice(&self) -> &[u8] {
        self.edges.get(..self.len).unwrap_or_default()
    }
}

/// The bands one SBR header sets up at one core rate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bands {
    master: Edges,
    crossover: usize,
    low: Edges,
    noise: Edges,
}

impl Bands {
    /// The bands `settings` set up at core sample rate index `rate` (as AAC's setup codes it).
    /// Refused, as ffmpeg refuses them, are headers whose range would end at or before its
    /// start or span more subbands than ffmpeg takes at the rate, whose master table would
    /// hold a band of no width or no bands, whose crossover leaves no band or starts the range
    /// past subband 32; and core rates at which no header decoded in both decoders.
    pub fn new(rate: usize, settings: &BandSettings) -> Result<Self, Error> {
        let invalid = |what| Error::Invalid { at: 0, what };
        let unmeasured = Error::Unsupported {
            at: 0,
            what: "SBR at a core rate or start not measured",
        };
        let (Some(Some(starts)), Some(Some(stops)), Some(&most)) = (
            SBR_START.get(rate),
            SBR_STOP.get(rate),
            SBR_MAX_SUBBANDS.get(rate),
        ) else {
            return Err(unmeasured);
        };
        let k0 = *starts
            .get(usize::from(settings.start))
            .ok_or(invalid("an SBR start band"))?;
        if k0 == 0 {
            return Err(unmeasured);
        }
        let k2 = match settings.stop {
            14 => (2 * k0).min(64),
            15 => (3 * k0).min(64),
            s => *stops
                .get(usize::from(s))
                .ok_or(invalid("an SBR stop band"))?,
        };
        if k2 <= k0 || k2 - k0 > most {
            return Err(invalid("an SBR range of more subbands than SBR has"));
        }
        let master = match settings.frequency_scale {
            0 => even(k0, k2, settings.alter_scale)?,
            fs => octaves(k0, k2, fs, settings.alter_scale)?,
        };
        let crossover = usize::from(settings.crossover);
        let high = master.as_slice().get(crossover..).unwrap_or_default();
        let (&kx, &top) = high
            .first()
            .zip(high.last())
            .filter(|_| high.len() >= 2)
            .ok_or(invalid("an SBR crossover past the master table"))?;
        if kx > SBR_MAX_FIRST {
            return Err(invalid("an SBR range starting past the core's subbands"));
        }
        let low = halve(high);
        let noise = noise(&low, kx, top, settings.noise_bands);
        Ok(Self {
            master,
            crossover,
            low,
            noise,
        })
    }

    /// The master table's edges.
    pub fn master(&self) -> &[u8] {
        self.master.as_slice()
    }

    /// The high-resolution bands' edges: the master table from the crossover on.
    pub fn high(&self) -> &[u8] {
        self.master
            .as_slice()
            .get(self.crossover..)
            .unwrap_or_default()
    }

    /// The low-resolution bands' edges.
    pub fn low(&self) -> &[u8] {
        self.low.as_slice()
    }

    /// The noise floor bands' edges.
    pub fn noise(&self) -> &[u8] {
        self.noise.as_slice()
    }

    /// The first subband SBR makes.
    pub fn first(&self) -> u8 {
        self.high().first().copied().unwrap_or_default()
    }

    /// The subband after the last SBR makes.
    pub fn end(&self) -> u8 {
        self.high().last().copied().unwrap_or_default()
    }
}

/// Rounds half up, as the measured tables do.
fn round(x: f64) -> i32 {
    (x + 0.5).floor() as i32
}

/// Frequency scale 0: bands of one subband, or of two with the alter scale; the subbands
/// left over or missing widen or narrow bands from the top or the bottom.
fn even(k0: u8, k2: u8, alter: bool) -> Result<Edges, Error> {
    let span = i32::from(k2 - k0);
    let (width, count) = if alter {
        (2, 2 * round(f64::from(span) / 4.0))
    } else {
        (1, 2 * (span / 2))
    };
    if count <= 0 {
        return Err(Error::Invalid {
            at: 0,
            what: "an SBR master table of no bands",
        });
    }
    let mut widths = [width; MAX_EDGES];
    let widths = widths.get_mut(..count as usize).ok_or(Error::Invalid {
        at: 0,
        what: "an SBR master table of more bands than subbands",
    })?;
    let mut left = span - count * width;
    for w in widths.iter_mut() {
        if left >= 0 {
            break;
        }
        *w -= 1;
        left += 1;
    }
    for w in widths.iter_mut().rev() {
        if left <= 0 {
            break;
        }
        *w += 1;
        left -= 1;
    }
    widths.sort_unstable();
    stack(k0, widths)
}

/// Frequency scales 1 to 3: bands spaced evenly by octave, in one region or, past a span of
/// `SBR_TWO_REGIONS`, two: an octave from the start, then the rest, its bands widened by
/// `SBR_ALTER_WARP` with the alter scale and none narrower than the first region's widest.
fn octaves(k0: u8, k2: u8, scale: u8, alter: bool) -> Result<Edges, Error> {
    let per_octave = f64::from(*SBR_BANDS_PER_OCTAVE.get(usize::from(scale) - 1).ok_or(
        Error::Invalid {
            at: 0,
            what: "an SBR frequency scale",
        },
    )?);
    let two = f64::from(k2) / f64::from(k0) > SBR_TWO_REGIONS;
    let k1 = if two { 2 * k0 } else { k2 };
    let mut first = [0i32; MAX_EDGES];
    let first = region(k0, k1, per_octave, &mut first)?;
    let mut edges = stack(k0, first)?;
    if two {
        let warp = if alter { SBR_ALTER_WARP } else { 1.0 };
        let mut second = [0i32; MAX_EDGES];
        let second = region(k1, k2, per_octave / warp, &mut second)?;
        let widest = first.last().copied().unwrap_or_default();
        if let (Some(&low), Some(&high)) = (second.first(), second.last())
            && low < widest
        {
            let change = (widest - low).min((high - low) / 2);
            if let Some(w) = second.first_mut() {
                *w += change;
            }
            if let Some(w) = second.last_mut() {
                *w -= change;
            }
            second.sort_unstable();
        }
        let mut at = i32::from(k1);
        for &w in second.iter() {
            at += w;
            edges.push(u8::try_from(at).map_err(|_| bad_width())?);
        }
    }
    Ok(edges)
}

fn bad_width() -> Error {
    Error::Invalid {
        at: 0,
        what: "an SBR master table with a band of no width",
    }
}

/// The widths of an even number of bands from `a` to `b`, spaced evenly by octave at
/// `per_octave` bands an octave, narrowest first, in `out`.
fn region(a: u8, b: u8, per_octave: f64, out: &mut [i32; MAX_EDGES]) -> Result<&mut [i32], Error> {
    let ratio = f64::from(b) / f64::from(a);
    let count = 2 * round(per_octave * ratio.log2() / 2.0);
    if count <= 0 {
        return Err(Error::Invalid {
            at: 0,
            what: "an SBR master table region of no bands",
        });
    }
    let n = count as usize;
    let widths = out.get_mut(..n).ok_or(bad_width())?;
    let mut previous = i32::from(a);
    for (i, w) in widths.iter_mut().enumerate() {
        let next = round(f64::from(a) * ratio.powf((i + 1) as f64 / f64::from(count)));
        *w = next - previous;
        previous = next;
    }
    widths.sort_unstable();
    if widths.first().is_none_or(|&w| w <= 0) {
        return Err(bad_width());
    }
    Ok(widths)
}

/// Edges from `start` on, each the last plus the next width.
fn stack(start: u8, widths: &[i32]) -> Result<Edges, Error> {
    let mut edges = Edges::EMPTY;
    edges.push(start);
    let mut at = i32::from(start);
    for &w in widths {
        if w <= 0 {
            return Err(bad_width());
        }
        at += w;
        edges.push(u8::try_from(at).map_err(|_| bad_width())?);
    }
    Ok(edges)
}

/// The low-resolution table: every other high-resolution edge, from the first when the
/// count of bands is even and from the second, after the first, when it is odd.
fn halve(high: &[u8]) -> Edges {
    let mut low = Edges::EMPTY;
    let bands = high.len() - 1;
    if let Some(&first) = high.first() {
        low.push(first);
    }
    for (i, &e) in high.iter().enumerate().skip(1) {
        if (bands - i).is_multiple_of(2) {
            low.push(e);
        }
    }
    low
}

/// The noise floor bands: `SBR_NOISE_BANDS_PER_OCTAVE` an octave of SBR's range, at least
/// one, their edges low-resolution edges spread as evenly as the count allows. With more noise
/// bands than low-resolution bands, the first ones have no width.
fn noise(low: &Edges, kx: u8, k2: u8, field: u8) -> Edges {
    let per_octave = f64::from(
        SBR_NOISE_BANDS_PER_OCTAVE
            .get(usize::from(field))
            .copied()
            .unwrap_or_default(),
    );
    let span = (f64::from(k2) / f64::from(kx)).log2();
    let count = round(per_octave * span).max(1) as usize;
    let bands = low.len - 1;
    let mut out = Edges::EMPTY;
    let edges = low.as_slice();
    let mut at = 0;
    out.push(edges.first().copied().unwrap_or_default());
    for k in 0..count {
        at += (bands - at) / (count - k);
        out.push(edges.get(at).copied().unwrap_or_default());
    }
    out
}

#[cfg(test)]
mod tests;
