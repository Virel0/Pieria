//! AV1 on the processor: `pieria-av1enc` given the pictures [`super`] is, and its temporal units
//! made what a container holds. Each unit shows one picture, in the order they came, and holds
//! the hidden frames coded before it, where pictures are coded in groups ([`BETWEEN`]); a unit
//! may then come out some pictures after its own went in.

use std::collections::VecDeque;

use pieria_av1enc::{Gop, Picture, Preset, Rate, Signal, Tiling, Tools};
use pieria_core::{Error, Limits, Threads};
use pieria_gpu::encode::av1;
use pieria_h264enc::Chroma;
use pieria_headers::hdr::{ContentLight, HdrLight, Mastering, av1_light_obus};
use pieria_hevcenc::Described;

use super::codecs::{Coded, Codes, Rate as Asked};
use crate::Failure;
use crate::transcode::encode::Decoded;
use crate::transcode::encoders::Shape;

/// The quantizer index a run at a bit rate starts from: its first key picture is coded again where
/// that takes half or twice the bits it should.
const FIRST_QUANTIZER: u8 = 110;

/// The least samples of luma in a picture split into tiles, which threads write side by side and
/// decoders read so. How many there are hangs on the picture's size alone, so that a run gives the
/// same bytes on any number of threads.
const TILED: u64 = 500_000;

/// The most pictures coded as one group, the last first and the rest between two others. One:
/// each picture is coded as it comes. The encoder is ready for 2
/// (`docs/benchmarks/2026-12-31-av1-between.md`), which gives a unit some pictures after its own
/// went in.
const BETWEEN: u32 = 1;

/// `seq_level_idx` 31, which claims no level's limits.
const NO_LEVEL: u8 = 31;

/// The length of the temporal delimiter each of the encoder's units starts with.
const DELIMITER: usize = 2;

/// An encoder's settings.
#[derive(Debug, Clone, Copy)]
pub(super) struct Settings {
    encoder: pieria_av1enc::Settings,
    rate: Rate,
    /// The most pictures from one key picture to the next.
    interval: u32,
    level: u8,
    described: Described,
}

impl Settings {
    /// The settings for pictures of `shape` at the rate `asked`.
    pub(super) fn new(shape: &Shape, asked: &Asked) -> Result<Self, Failure> {
        let [width, height] = shape.size;
        let [num, den] = shape.frame_rate;
        let (quantizer, rate, peak) = match *asked {
            Asked::Quantiser(0) => {
                return Err(refused("--qp 0, coding without loss, isn't supported"));
            }
            Asked::Quantiser(quantizer) => (quantizer, Rate::ConstantQuality, None),
            Asked::Bits([bits_per_second, most, _]) => {
                let rate = Rate::TargetBitrate {
                    bits_per_second,
                    frame_rate: (num, den),
                };
                (FIRST_QUANTIZER, rate, Some(most))
            }
        };
        let level = |peak| av1::level(shape.size, shape.frame_rate, peak, NO_LEVEL.into());
        let level = match (level(peak), peak) {
            (Ok(level), _) => level.idc,
            (Err(_), Some(_)) if level(None).is_ok() => {
                return Err(refused("no level of AV1 takes that bit rate"));
            }
            (Err(_), _) => NO_LEVEL,
        };
        Ok(Self {
            encoder: pieria_av1enc::Settings {
                width,
                height,
                bit_depth: shape.depth,
                quantizer,
            },
            rate,
            interval: shape.gop.max(1),
            level,
            described: Described::default(),
        })
    }

    /// Has the stream say `described` of its pictures.
    pub(super) fn describe(&mut self, described: Described) {
        self.described = described;
    }

    /// An encoder on `threads`.
    pub(super) fn open(&self, threads: Threads, limits: &Limits) -> Result<Encoder, Error> {
        let pieria_av1enc::Settings { width, height, .. } = self.encoder;
        let split = u8::from(u64::from(width) * u64::from(height) >= TILED);
        let tiling = Tiling {
            carry_cdfs: true,
            ..Tiling::uniform(split, split)
        };
        let signal = Signal {
            colour: self.described.colour,
            full_range: self.described.full_range,
            // Of H.273's places AV1 names two: type 0's, taken where nothing is said, and type 2's.
            chroma_position: match self.described.siting {
                Some(2) => 2,
                _ => 0,
            },
            least_level: self.level,
        };
        let gop = Gop::tiled(self.encoder, self.interval, &tiling, limits)?
            .with_preset(Preset::LIVE)
            .with_tools(Tools {
                restoration: false,
                ..Tools::ALL
            })
            .with_threads(threads)
            .with_rate(self.rate)?
            .with_signal(signal)?
            .with_between(BETWEEN);
        Ok(Encoder {
            header: gop.encoder().sequence_header(),
            light: av1_light_obus(&light(&self.described)),
            gop,
            size: [width as usize, height as usize],
            planes: Default::default(),
            coded: VecDeque::new(),
            pushed: 0,
        })
    }
}

/// The light `described` gives, its primaries red first as AV1 has them.
fn light(described: &Described) -> HdrLight {
    HdrLight {
        mastering: described.mastering.map(|m| {
            let [green, blue, red] = m.primaries;
            let [max, min] = m.luminance.map(u64::from);
            Mastering {
                primaries: [red, green, blue],
                white: m.white,
                max_luminance: max,
                min_luminance: min,
            }
        }),
        content: described
            .content_light
            .map(|[max_cll, max_fall]| ContentLight { max_cll, max_fall }),
        ..HdrLight::default()
    }
}

fn refused(why: &str) -> Failure {
    Failure::new(4, format!("AV1 on the processor: {why}"))
}

/// The encoder at work.
pub(super) struct Encoder {
    gop: Gop,
    size: [usize; 2],
    /// The sequence header each of its units has.
    header: Vec<u8>,
    /// The metadata a key picture has before its frame.
    light: Vec<u8>,
    /// The picture being coded.
    planes: [Vec<u16>; 3],
    coded: VecDeque<Coded>,
    pushed: u64,
}

impl Encoder {
    /// Reads `picture` into the planes, whatever way its samples lie.
    fn read(&mut self, picture: &Decoded) -> Result<(), Error> {
        let [width, height] = self.size;
        let half = [width.div_ceil(2), height.div_ceil(2)];
        let [y, u, v] = &mut self.planes;
        if let Some(shared) = &picture.shared {
            for (n, (plane, [w, h])) in [(y, self.size), (u, half), (v, half)]
                .into_iter()
                .enumerate()
            {
                let (samples, stride) = shared.plane(n);
                plane.clear();
                for line in samples.chunks(stride.max(1)).take(h) {
                    let line = line.get(..w).ok_or(OTHER_SIZE)?;
                    plane.extend(line.iter().map(|&s| u16::from(s)));
                }
            }
            return Ok(());
        }
        let luma = width * height;
        let chroma = picture.chroma;
        if picture.depth == 8 {
            split(&picture.data, luma, chroma, [y, u, v], |&s| u16::from(s));
        } else {
            // P010's samples are the upper bits of theirs.
            let (samples, _) = picture.data.as_chunks::<2>();
            split(samples, luma, chroma, [y, u, v], |&s| {
                u16::from_le_bytes(s) >> 6
            });
        }
        Ok(())
    }
}

const OTHER_SIZE: Error = Error::Invalid {
    at: 0,
    what: "a picture of another size than the encoder's",
};

/// Splits `samples`, `luma` of them luma's and the rest as `chroma` says, into planes. What isn't
/// there is left out, and the encoder refuses planes of another size than its own.
fn split<T>(
    samples: &[T],
    luma: usize,
    chroma: Chroma,
    [y, u, v]: [&mut Vec<u16>; 3],
    value: impl Fn(&T) -> u16,
) {
    let (luma, rest) = samples.split_at(luma.min(samples.len()));
    [&mut *y, u, v].into_iter().for_each(Vec::clear);
    y.extend(luma.iter().map(&value));
    match chroma {
        Chroma::Pairs => {
            let (pairs, _) = rest.as_chunks::<2>();
            u.extend(pairs.iter().map(|[s, _]| value(s)));
            v.extend(pairs.iter().map(|[_, s]| value(s)));
        }
        Chroma::Planes => {
            let (first, second) = rest.split_at(rest.len() / 2);
            u.extend(first.iter().map(&value));
            v.extend(second.iter().map(&value));
        }
    }
}

impl Codes for Encoder {
    fn push(&mut self, picture: Decoded, key: bool) -> Result<Option<Vec<u8>>, Error> {
        self.read(&picture)?;
        if key {
            self.gop.start_group();
        }
        let [y, u, v] = &self.planes;
        let units = self.gop.push(&Picture { y, u, v })?;
        // A key picture's unit is the last of those its push gives: the ones before it show
        // the pictures that were held back.
        let last = units.len().saturating_sub(1);
        for (n, unit) in units.into_iter().enumerate() {
            self.unit(unit.data, key && n == last)?;
        }
        // A shared picture has no buffer to give back.
        Ok(picture.shared.is_none().then_some(picture.data))
    }

    fn take(&mut self) -> Option<Coded> {
        self.coded.pop_front()
    }

    fn finish(&mut self) -> Result<(), Error> {
        for unit in self.gop.flush()? {
            self.unit(unit.data, false)?;
        }
        Ok(())
    }
}

impl Encoder {
    /// Takes the temporal unit `data`, which shows the next picture, a key picture if `key`.
    fn unit(&mut self, mut data: Vec<u8>, key: bool) -> Result<(), Error> {
        // Every unit of the encoder's has the sequence header, which a container's says key
        // pictures by: theirs keep it, and the light goes after it.
        let header = DELIMITER..DELIMITER + self.header.len();
        if data.get(header.clone()) != Some(&self.header) {
            return Err(Error::Invalid {
                at: 0,
                what: "an AV1 unit that doesn't start with its sequence header",
            });
        }
        if key {
            data.splice(header.end..header.end, self.light.iter().copied());
        } else {
            data.drain(header);
        }
        self.coded.push_back(Coded {
            data,
            number: self.pushed,
            key,
        });
        self.pushed += 1;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
