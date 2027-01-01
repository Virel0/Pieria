//! Tone mapping, sample by sample: the picture shader's maths (`pieria-gpu/shaders/picture.comp`)
//! with its powers taken from tables.
//!
//! A sample's Y', Cb and Cr give the places of R', G' and B' in the table of [`Curves::light`].
//! What the shader then does to all three alike, BT.2390's curve and HLG's system gamma, depends
//! on their luminance alone, so one more table has it as a factor. The last one has BT.1886's
//! inverse. The tables of light and of the SDR signal are read by the bits of a 32-bit float, its
//! exponent and the first bits of its fraction, so their steps are as fine beside dark values as
//! beside bright ones.

use crate::colour::{Codes, Rows, codes};
use crate::plain::{self, Mix};
use crate::simd::{self, Level};
use crate::{Matrix, Transfer};
use pieria_core::Error;

/// The samples taken through at once.
pub(crate) const LANES: usize = 64;

/// A value for each sample.
pub(crate) type Lanes<T> = [T; LANES];

/// The last place in [`Curves::light`], R', G' or B' of 1: four places to a step of 10 bits in the
/// narrow range.
pub(crate) const TOP: i32 = 4 * 876;

/// The bits a [`Mix`] drops that makes a place.
pub(crate) const PLACE: i32 = 16;

/// How a table is read by a float's bits: from 2^-`OCTAVES` on, 2^`STEPS` places to an octave.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ByBits<const OCTAVES: i32, const STEPS: i32>;

impl<const OCTAVES: i32, const STEPS: i32> ByBits<OCTAVES, STEPS> {
    /// The bits dropped.
    pub(crate) const DROP: i32 = 23 - STEPS;
    /// The place of 2^-`OCTAVES`.
    pub(crate) const FIRST: i32 = (127 - OCTAVES) << STEPS;
    /// The place of 1, the last one.
    pub(crate) const LAST: i32 = OCTAVES << STEPS;

    /// The place of `value`, not below 0: those below 2^-`OCTAVES` have the first, and those above
    /// 1 the last.
    pub(crate) fn place(value: f32) -> u16 {
        let place = (value.to_bits() as i32 >> Self::DROP) - Self::FIRST;
        place.clamp(0, Self::LAST) as u16
    }

    /// The first value of `place` and the first of the next.
    fn span(place: i32) -> [f64; 2] {
        [place, place + 1].map(|place| {
            let bits = (place + Self::FIRST) << Self::DROP;
            f64::from(f32::from_bits(bits as u32))
        })
    }

    /// The table of `of`: each place's value is that of its middle, and the last one's that of 1.
    fn table<T>(of: impl Fn(f64) -> T) -> Vec<T> {
        let places = (0..Self::LAST).map(|place| {
            let [first, next] = Self::span(place);
            f64::midpoint(first, next)
        });
        places.chain([1.0]).map(of).collect()
    }

    /// The table of the straight lines that meet `of` at both ends of each place: what each is at 0
    /// and how it rises. The first place, which all below it have too, and the last are level.
    pub(crate) fn lines(of: impl Fn(f64) -> f64) -> Vec<[f32; 2]> {
        let places = (0..Self::LAST).map(|place| {
            let [first, next] = Self::span(place);
            let [low, high] = [first, next].map(&of);
            let rise = if place > 0 {
                (high - low) / (next - first)
            } else {
                0.0
            };
            [(low - rise * first) as f32, rise as f32]
        });
        places.chain([[of(1.0) as f32, 0.0]]).collect()
    }
}

/// How luminance is placed among the factors.
pub(crate) type Luminance = ByBits<24, 5>;

/// How linear SDR light is placed among its signals.
pub(crate) type Sdr = ByBits<22, 8>;

/// What 1 is in [`Curves::signal`].
const SIGNAL: f64 = 16_384.0;

/// ST 2084's constants, as BT.2100's table 4 gives them.
const M1: f64 = 2610.0 / 16384.0;
const M2: f64 = 2523.0 / 4096.0 * 128.0;
const C1: f64 = 3424.0 / 4096.0;
const C2: f64 = 2413.0 / 4096.0 * 32.0;
const C3: f64 = 2392.0 / 4096.0 * 32.0;

/// PQ's EOTF: light, 1 being 10,000 cd/m2.
fn pq_eotf(e: f64) -> f64 {
    let p = e.clamp(0.0, 1.0).powf(1.0 / M2);
    ((p - C1).max(0.0) / (C2 - C3 * p)).powf(1.0 / M1)
}

/// Its inverse.
pub(crate) fn pq_inverse(y: f64) -> f64 {
    let p = y.clamp(0.0, 1.0).powf(M1);
    ((C1 + C2 * p) / (1.0 + C3 * p)).powf(M2)
}

/// HLG's inverse OETF: scene light from 0 to 1 (BT.2100's table 5).
fn hlg_scene(e: f64) -> f64 {
    let a: f64 = 0.178_832_77;
    let b = 1.0 - 4.0 * a;
    let c = 0.5 - a * (4.0 * a).ln();
    match e.clamp(0.0, 1.0) {
        e if e <= 0.5 => e * e / 3.0,
        e => (((e - c) / a).exp() + b) / 12.0,
    }
}

/// The EETF of Report ITU-R BT.2390-8, 5.4.1, from a mastering display of `black` to `white` to a
/// display of 0 to `target`, all in cd/m2, on light of which 1 is 10,000 cd/m2.
fn eetf([black, white, target]: [f64; 3]) -> impl Fn(f64) -> f64 {
    let [black, white, low, high] = [black, white, 0.0, target].map(|l| pq_inverse(l / 10_000.0));
    let span = white - black;
    let [low, high] = [low, high].map(|l| (l - black) / span);
    let knee = 1.5 * high - 0.5;
    move |light| {
        let e1 = ((pq_inverse(light) - black) / span).clamp(0.0, 1.0);
        let e2 = if e1 >= knee && knee < 1.0 {
            let t = (e1 - knee) / (1.0 - knee);
            let (t2, t3) = (t * t, t * t * t);
            (2.0 * t3 - 3.0 * t2 + 1.0) * knee
                + (t3 - 2.0 * t2 + t) * (1.0 - knee)
                + (3.0 * t2 - 2.0 * t3) * high
        } else {
            e1
        };
        pq_eotf((e2 + low * (1.0 - e2).powi(4)) * span + black)
    }
}

/// The powers of a transfer and a display, as tables.
#[derive(Debug, Clone)]
pub(crate) struct Curves {
    /// Light for each place of R', G' or B': the display's in PQ, 1 being 10,000 cd/m2, and the
    /// scene's in HLG.
    pub(crate) light: Table<f32, 4096>,
    /// What light of a luminance is multiplied by to be the SDR display's, whose white is 1, as
    /// lines over luminance.
    pub(crate) factor: Table<[f32; 2], 1024>,
    /// The signal of linear SDR light.
    pub(crate) signal: Table<i16, 8192>,
}

/// HLG's reference display (BT.2100's note 5f): its peak in cd/m2, and its system gamma.
const HLG: [f64; 2] = [1000.0, 1.2];

impl Curves {
    /// The curves from light of `transfer`, mastered on a display of `black` to `white` cd/m2, to a
    /// display whose white is `target`.
    fn new(transfer: Transfer, range @ [_, _, target]: [f64; 3]) -> Self {
        let curve = eetf(range);
        let white = 10_000.0 / target;
        let factor = |luminance: f64| {
            // What makes it the light of HLG's display first.
            let shown = match transfer {
                Transfer::Pq => 1.0,
                Transfer::Hlg => luminance.powf(HLG[1] - 1.0) * HLG[0] / 10_000.0,
            };
            curve(luminance * shown) / luminance * white
        };
        let light = (0..=TOP).map(|place| {
            let e = f64::from(place) / f64::from(TOP);
            match transfer {
                Transfer::Pq => pq_eotf(e) as f32,
                Transfer::Hlg => hlg_scene(e) as f32,
            }
        });
        let mut signal = Sdr::table(|l| (l.powf(1.0 / 2.4) * SIGNAL).round() as i16);
        // Everything darker is there too.
        if let Some(first) = signal.first_mut() {
            *first = 0;
        }
        Self {
            light: table(light),
            factor: table(Luminance::lines(factor).into_iter()),
            signal: table(signal.into_iter()),
        }
    }
}

/// BT.2020's red, green and blue in luminance.
const LUMINANCE: [f64; 3] = [0.2627, 0.6780, 0.0593];

/// Linear BT.2020 RGB as linear BT.709 RGB, by the primaries and the white of BT.2020-2's table 3
/// and BT.709-6's items 1.3 and 1.4.
const TO_BT709: Rows = [
    [
        1.660_491_002_108_434_3,
        -0.587_641_138_788_549_5,
        -0.072_849_863_319_884_9,
    ],
    [
        -0.124_550_474_521_590_6,
        1.132_899_897_125_96,
        -0.008_349_422_604_369_5,
    ],
    [
        -0.018_150_763_354_905_2,
        -0.100_578_898_008_007_4,
        1.118_729_661_362_913,
    ],
];

/// The numbers the steps between the tables take.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Light {
    /// Red's, green's and blue's shares of luminance.
    pub(crate) luminance: [f32; 3],
    /// How far BT.709's red, green and blue lie from luminance, by how far BT.2020's red and its
    /// blue lie from its green: greys are the same in both.
    pub(crate) apart: [[f32; 2]; 3],
}

/// How the three channels of a picture that isn't Y'CbCr give light, as those of Dolby Vision's
/// profile 5 do. A channel's samples are from 0 to 1, the largest its depth has.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Coding {
    /// What each channel counts from.
    pub zeros: [f64; 3],
    /// Three PQ signals, row by row, of the channels.
    pub signals: Rows,
    /// Linear BT.2020 RGB, row by row, of those signals' light, kept between 0 and 1.
    pub light: Rows,
}

/// Why pictures aren't taken as a [`Coding`] says.
pub(crate) const NOT_CODED: Error = Error::Unsupported {
    at: 0,
    what: "another coding of pictures than PQ ones that are tone-mapped or put out as HDR10",
};

/// [`Coding`] over samples and places.
#[derive(Debug, Clone)]
pub(crate) struct Coded {
    /// The places of the three signals by the samples, and where they are for samples of 0.
    pub(crate) places: [([f32; 3], f32); 3],
    pub(crate) light: [[f32; 3]; 3],
    /// Light at each place between the half before it and the half after, as a line.
    lines: Table<[f32; 2], 4096>,
}

impl Coded {
    /// `coding` of samples of which `one` is 1, over the `lines` of one before it if there was one.
    pub(crate) fn new(coding: &Coding, one: f64, before: Option<Self>) -> Result<Self, Error> {
        let numbers = coding.signals.iter().chain(&coding.light).flatten();
        if !numbers.chain(&coding.zeros).all(|n| n.abs() <= 65_536.0) {
            return Err(Error::Invalid {
                at: 0,
                what: "a coding of colours",
            });
        }
        let top = f64::from(TOP);
        let [a, b, c] = coding.zeros;
        let lines = before.map_or_else(
            || {
                let places = (0..=TOP).map(|place| {
                    let light = |place: f64| pq_eotf(place / top);
                    let place = f64::from(place);
                    let [low, high] = [place - 0.5, place + 0.5].map(light);
                    // The curve bends one way within a place, by two thirds of what it does in
                    // the middle on average.
                    let bent = (light(place) - f64::midpoint(low, high)) * 2.0 / 3.0;
                    let middle = f64::midpoint(low, high) + bent;
                    [(middle - (high - low) * place) as f32, (high - low) as f32]
                });
                table(places)
            },
            |before| before.lines,
        );
        Ok(Self {
            places: coding.signals.map(|[x, y, z]| {
                let of = |k: f64| (k * top / one) as f32;
                (
                    [of(x), of(y), of(z)],
                    (-(x * a + y * b + z * c) * top) as f32,
                )
            }),
            light: coding.light.map(|row| row.map(|k| k as f32)),
            lines,
        })
    }

    /// The light of `samples`, as [`Tone::signal`] takes it.
    pub(crate) fn rgb(&self, samples: &[Lanes<i16>; 3]) -> [Lanes<f32>; 3] {
        let light = self.places.map(|by| {
            let (mut at, mut places) = ([0.0; LANES], [0; LANES]);
            plain::coded(samples, by, (&mut at, &mut places));
            let mut light = [0.0; LANES];
            let lines = read(&self.lines, &places);
            for ((light, at), [start, rise]) in light.iter_mut().zip(&at).zip(lines) {
                *light = start + rise * at;
            }
            light
        });
        self.light.map(|by| {
            let mut out = [0.0; LANES];
            plain::blend(&light, by, &mut out);
            out
        })
    }
}

/// Tone mapping from pictures of one kind.
#[derive(Debug, Clone)]
pub(crate) struct Tone {
    /// The places of R', G' and B'.
    places: [Mix; 3],
    curves: Curves,
    /// What pictures are instead of Y'CbCr.
    coded: Option<Coded>,
    transfer: Transfer,
    light: Light,
    /// Luma, Cb and Cr of the SDR signal.
    out: [Mix; 3],
}

impl Tone {
    /// From pictures whose luma and chroma are as `given`, in `transfer` with BT.2020's matrix, to
    /// narrow-range BT.709, as [`Curves::new`] says of `range`.
    pub(crate) fn new([luma, chroma]: [Codes; 2], transfer: Transfer, range: [f64; 3]) -> Self {
        const BT2020: Matrix = Matrix {
            kr: 0.2627,
            kb: 0.0593,
        };
        const BT709: Matrix = Matrix {
            kr: 0.2126,
            kb: 0.0722,
        };
        let place = Codes {
            one: f64::from(TOP),
            zero: 0.0,
        };
        let signal = Codes {
            one: SIGNAL,
            zero: 0.0,
        };
        let apart = TO_BT709.map(|[r, _, b]| {
            let [kr, _, kb] = LUMINANCE;
            [(r - kr) as f32, (b - kb) as f32]
        });
        let [y, cb, cr] = BT709.of_rgb();
        let [to_luma, to_chroma] = codes(false, 1.0);
        let out = |row, to| Mix::new(row, [signal; 3], to);
        Self {
            places: BT2020
                .to_rgb()
                .map(|row| Mix::to(PLACE, row, [luma, chroma, chroma], place)),
            curves: Curves::new(transfer, range),
            coded: None,
            transfer,
            light: Light {
                luminance: LUMINANCE.map(|k| k as f32),
                apart,
            },
            out: [out(y, to_luma), out(cb, to_chroma), out(cr, to_chroma)],
        }
    }

    /// Has samples, `one` of them 1, taken as `coding` says.
    pub(crate) fn code(&mut self, coding: &Coding, one: f64) -> Result<(), Error> {
        if self.transfer != Transfer::Pq {
            return Err(NOT_CODED);
        }
        self.coded = Some(Coded::new(coding, one, self.coded.take())?);
        Ok(())
    }

    /// The light of samples of the source that are Y'CbCr.
    fn rgb(&self, level: Level, samples: &[Lanes<i16>; 3]) -> [Lanes<f32>; 3] {
        self.places.map(|by| {
            let mut places = [0; LANES];
            simd::places(level, samples, &by, &mut places);
            read(&self.curves.light, &places)
        })
    }

    /// The SDR signal's R', G' and B' of samples of the source.
    fn signal(&self, level: Level, samples: &[Lanes<i16>; 3]) -> [Lanes<i16>; 3] {
        let Curves { factor, signal, .. } = &self.curves;
        let rgb = match &self.coded {
            Some(coded) => coded.rgb(samples),
            None => self.rgb(level, samples),
        };
        let (mut luminance, mut places) = ([0.0; LANES], [0; LANES]);
        plain::luminance(&rgb, &self.light, (&mut luminance, &mut places));
        let mut sdr = [[0; LANES]; 3];
        let mut lines = [[0.0; LANES]; 2];
        let [starts, rises] = &mut lines;
        for ((start, rise), line) in starts.iter_mut().zip(rises).zip(read(factor, &places)) {
            [*start, *rise] = line;
        }
        simd::sdr(level, &rgb, (&luminance, &lines), &self.light, &mut sdr);
        sdr.map(|places| read(signal, &places))
    }

    /// Puts what `samples` of the source become in `out`: luma alone, or Cb and Cr (`chroma`).
    pub(crate) fn row(
        &self,
        level: Level,
        samples: [&[i16]; 3],
        chroma: bool,
        out: [&mut [u8]; 2],
    ) {
        let [y, cb, cr] = &self.out;
        let [mut first, mut second] = out;
        let count = first.len();
        for start in (0..count).step_by(LANES) {
            let lanes = LANES.min(count - start);
            let taken = samples.map(|row| {
                let mut taken = [0; LANES];
                let row = row.get(start..start + lanes).unwrap_or_default();
                taken.iter_mut().zip(row).for_each(|(at, s)| *at = *s);
                taken
            });
            let signal = self.signal(level, &taken);
            let signal = signal.each_ref().map(|s| s.as_slice());
            let (now, rest) = first.split_at_mut(lanes);
            first = rest;
            if !chroma {
                simd::mix(level, signal, y, now);
                continue;
            }
            simd::mix(level, signal, cb, now);
            let (now, rest) = second.split_at_mut(lanes);
            second = rest;
            simd::mix(level, signal, cr, now);
        }
    }
}

/// A table with as many places as the next power of two, those after the last one unused, so that
/// reading it needs no check.
pub(crate) type Table<T, const ALL: usize> = Box<[T; ALL]>;

pub(crate) fn table<T: Copy + Default, const ALL: usize>(
    values: impl Iterator<Item = T>,
) -> Table<T, ALL> {
    let mut table = Box::new([T::default(); ALL]);
    table.iter_mut().zip(values).for_each(|(at, v)| *at = v);
    table
}

/// What `table` has at each place.
#[inline(always)]
pub(crate) fn read<T: Copy + Default, const ALL: usize>(
    table: &[T; ALL],
    places: &Lanes<u16>,
) -> Lanes<T> {
    places.map(|place| {
        table
            .get(usize::from(place) % ALL)
            .copied()
            .unwrap_or_default()
    })
}
