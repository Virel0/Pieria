//! `pieria convert [--threads N] FILE OUT --to aac [--bitrate KBPS | --quality Q] [--channels 1|2]
//! [--format m4a|adts] [--tag KEY=VALUE]...`: the file's first audio stream as AAC, as Melete's
//! music conversion has ffmpeg make it (`-map 0:a:0 -map_metadata 0 -vn -c:a aac [-ac 2] -b:a KBPS
//! -movflags +faststart -f ipod`): an M4A file with the tags given and an edit list for gapless
//! playback, or with `--format adts` a raw `.aac` stream (`docs/decisions/aac-conversion.md`).

use std::ffi::OsString;
use std::fs::File;
use std::io::BufWriter;
use std::ops::ControlFlow;

use pieria_aac::encoder::{Encoder, Rate, Settings};
use pieria_audio::Audio;
use pieria_core::audio::FloatBlock;
use pieria_core::{Error, Limits, Threads};
use pieria_downmix::{Downmix, Layout, Levels};
use pieria_fmp4::Tag;
use pieria_probe::speakers::LFE1;
use pieria_resample::Resampler;

use crate::cut::whole;
use crate::input::open_audio;
use crate::m4a::M4a;
#[cfg(test)]
use crate::open;
use crate::{Failure, USAGE, failure};

pub(crate) mod layout;
mod output;

use output::Output;

/// What the command was asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Options {
    pub(crate) input: OsString,
    pub(crate) output: OsString,
    /// kbit/s, or ffmpeg's default for the channels.
    pub(crate) bit_rate: Option<u32>,
    /// A quality from 0 (best) to 9, in place of a bit rate.
    pub(crate) quality: Option<u8>,
    /// 1 or 2, or the source's.
    pub(crate) channels: Option<u8>,
    pub(crate) adts: bool,
    pub(crate) tags: Vec<Tag>,
    /// The tags given with `--tag`, and whether to copy the source's first (`--copy-tags`).
    pub(crate) given: crate::convert::tags::Given,
    pub(crate) threads: Threads,
}

/// Whether `convert`'s arguments (those after it) ask for AAC, which this module makes.
pub(crate) fn wanted(args: &[OsString]) -> bool {
    args.windows(2)
        .any(|w| matches!(w, [to, f] if to == "--to" && f == "aac"))
}

/// Reads the arguments after `convert`; `None` if they don't make sense.
pub(crate) fn options(args: &[OsString]) -> Option<Options> {
    let mut positional = Vec::new();
    let mut o = Options {
        input: OsString::new(),
        output: OsString::new(),
        bit_rate: None,
        quality: None,
        channels: None,
        adts: false,
        tags: Vec::new(),
        given: crate::convert::tags::Given::default(),
        // Measured once the arguments are known to be good: `Threads::free` takes 50 ms.
        threads: Threads::ONE,
    };
    let (mut to, mut given, mut tags) = (None, None, Vec::new());
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let mut value = || args.next().and_then(|v| v.to_str());
        match arg.to_str() {
            Some("--to") => to = Some(value()?),
            Some("--bitrate") => o.bit_rate = Some(value()?.parse().ok().filter(|&k| k > 0)?),
            Some("--quality") => o.quality = Some(value()?.parse().ok().filter(|&q| q <= 9)?),
            Some("--channels") => {
                o.channels = Some(value()?.parse().ok().filter(|c| (1..=2).contains(c))?)
            }
            Some("--format") => {
                o.adts = match value()? {
                    "m4a" => false,
                    "adts" => true,
                    _ => return None,
                }
            }
            Some("--tag") => {
                let (key, value) = value()?.split_once('=')?;
                tags.push((key.to_owned(), value.to_owned()));
            }
            Some("--copy-tags") => o.given.copy = true,
            Some("--threads") => {
                given = Some(Threads::new(
                    value()?.parse().ok().filter(|&n: &usize| n > 0)?,
                ))
            }
            Some(flag) if flag.starts_with("--") => return None,
            _ => positional.push(arg.clone()),
        }
    }
    let [input, output] = positional.as_slice() else {
        return None;
    };
    if to? != "aac" || (o.bit_rate.is_some() && o.quality.is_some()) {
        return None;
    }
    (o.input, o.output) = (input.clone(), output.clone());
    o.tags = crate::convert::tags::tags(&tags);
    o.given.tags = tags;
    o.threads = given.unwrap_or_else(crate::locked::free_threads);
    Some(o)
}

/// Runs the command on its arguments.
pub(crate) fn run(args: &[OsString]) -> Result<(), Failure> {
    let mut o = options(args).ok_or(Failure::new(2, USAGE.trim_end()))?;
    let source = open_audio(&o.input)?;
    if o.given.copy {
        let all = o.given.with_source(&source, &Limits::default())?;
        o.tags = crate::convert::tags::tags(&all);
    }
    // Read too, as an M4A file's frames move up once its movie box is known.
    let created = crate::locked::open_output(
        o.output.as_ref(),
        File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true),
    )
    .map_err(|e| Failure::new(1, format!("can't create the output: {}", e.kind())))?;
    let mut out = if o.adts {
        Output::Adts(BufWriter::with_capacity(1 << 20, created), None)
    } else {
        Output::M4a(M4a::new(created)?, None, None)
    };
    let mut job: Option<Job> = None;
    let mut refused: Option<Failure> = None;
    let limits = Limits::default();
    let decoded =
        pieria_audio::each_block_threaded(&source, None, &limits, o.threads, |audio, speakers| {
            let job = match &mut job {
                Some(job) => job,
                None => match Job::new(&o, audio, speakers, &limits, &mut out) {
                    Ok(made) => job.insert(made),
                    Err(why) => {
                        refused = Some(why);
                        return Ok(ControlFlow::Break(()));
                    }
                },
            };
            job.push(audio, &mut out)?;
            Ok(ControlFlow::Continue(()))
        });
    if let Some(why) = refused {
        return Err(why);
    }
    if decoded.is_ok() {
        whole(&source, &limits)?;
    }
    let finished = decoded.and_then(|_| {
        job.ok_or(Error::Unsupported {
            at: 0,
            what: "a stream without audio",
        })?
        .finish(&mut out)
    });
    if let Some(f) = out.failure() {
        return Err(f);
    }
    let fed = finished.map_err(failure)?;
    out.end(fed, &o.tags)
}

/// A block's channels and sample rate.
fn shape(audio: &Audio<'_>) -> (u8, u32) {
    match audio {
        Audio::Int(b) => (b.channels, b.sample_rate),
        Audio::Float(b) => (b.channels, b.sample_rate),
    }
}

/// The encoding under way: the channels folded where asked or needed and put in the order the
/// frames code them, resampled where the rate isn't one AAC has, encoded and written.
struct Job {
    encoder: Encoder,
    /// For each of the encoder's channels, the source (or folded) channel it takes.
    order: Vec<usize>,
    resampler: Option<Resampler>,
    fold: Option<Downmix>,
    /// The block's channels as floats, planar: all of them, folded, and in the encoder's order.
    all: Vec<f32>,
    folded: Vec<f32>,
    planar: Vec<f32>,
    /// The source's channels and rate, from its first block.
    shape: (u8, u32),
    /// Samples per channel given to the encoder, after any resampling.
    fed: u64,
}

impl Job {
    fn new(
        o: &Options,
        audio: &Audio<'_>,
        speakers: &[u32],
        limits: &Limits,
        out: &mut Output,
    ) -> Result<Self, Failure> {
        let (fold, order) = fold_and_order(o.channels, speakers)?;
        let (channels, rate) = shape(audio);
        let mut settings = Settings::new(layout::rate_for(rate), order.len() as u8);
        if let Some(kbps) = o.bit_rate {
            let least = 8000 * u32::from(settings.channels);
            let bits = kbps.saturating_mul(1000);
            settings.rate = Rate::Average(bits.clamp(least, settings.most_bit_rate()));
        }
        if let Some(q) = o.quality {
            settings.rate = Rate::Quality(q);
        }
        let encoder = Encoder::with_threads(settings, limits, o.threads).map_err(failure)?;
        let encoder = if o.adts { encoder.adts() } else { encoder };
        let resampler = (rate != settings.sample_rate)
            .then(|| Resampler::new(rate, settings.sample_rate, settings.channels, limits))
            .transpose()
            .map_err(failure)?;
        out.start(&settings);
        Ok(Self {
            encoder,
            order,
            resampler,
            fold,
            all: Vec::new(),
            folded: Vec::new(),
            planar: Vec::new(),
            shape: (channels, rate),
            fed: 0,
        })
    }

    /// Puts `audio`'s channels, folded where they are to be, in the encoder's order in `planar`.
    fn planar(&mut self, audio: &Audio<'_>) {
        let len = audio.len();
        let (channels, rate) = shape(audio);
        self.all.clear();
        for c in 0..usize::from(channels) {
            match audio {
                // Extending from the iterator itself, not an `Option` flattened, lets the copy
                // know its length.
                Audio::Int(b) => {
                    if let Some(samples) = b.channel_f32(c) {
                        self.all.extend(samples);
                    }
                }
                Audio::Float(b) => self.all.extend_from_slice(b.channel(c).unwrap_or_default()),
            }
        }
        let source = match &self.fold {
            Some(fold) => {
                let all = FloatBlock {
                    sample_rate: rate,
                    channels,
                    len,
                    samples: &self.all,
                };
                fold.floats(&all, &mut self.folded);
                &self.folded
            }
            None => &self.all,
        };
        self.planar.clear();
        for &c in &self.order {
            let at = c * len;
            self.planar
                .extend_from_slice(source.get(at..at + len).unwrap_or_default());
        }
    }

    /// Encodes `audio`, writing the frames it completes to `out`.
    fn push(&mut self, audio: &Audio<'_>, out: &mut Output) -> Result<(), Error> {
        if shape(audio) != self.shape {
            return Err(Error::Unsupported {
                at: 0,
                what: "audio whose channels or rate change midway",
            });
        }
        let len = audio.len();
        self.planar(audio);
        if self.planar.len() != len * self.order.len() {
            return Err(Error::Invalid {
                at: 0,
                what: "a block with fewer samples than it says",
            });
        }
        let block = FloatBlock {
            sample_rate: self.shape.1,
            channels: self.order.len() as u8,
            len,
            samples: &self.planar,
        };
        let encoder = &mut self.encoder;
        let fed = &mut self.fed;
        let mut each = |frame: &[u8]| out.frame(frame);
        match &mut self.resampler {
            Some(r) => r.push(&block, &mut |b| {
                *fed += b.len as u64;
                encoder.push(&b, &mut each)
            }),
            None => {
                *fed += block.len as u64;
                encoder.push(&block, &mut each)
            }
        }
    }

    /// Encodes what the resampler and the encoder still hold; gives the samples per channel the
    /// encoder was given.
    fn finish(mut self, out: &mut Output) -> Result<u64, Error> {
        let encoder = &mut self.encoder;
        let fed = &mut self.fed;
        if let Some(r) = &mut self.resampler {
            r.finish(&mut |b| {
                *fed += b.len as u64;
                encoder.push(&b, |frame| out.frame(frame))
            })?;
        }
        self.encoder.finish(|frame| out.frame(frame))?;
        Ok(self.fed)
    }
}

/// The fold a source with `speakers` takes and, for each of the encoder's channels, the channel
/// that feeds it: folded into mono or stereo where `channels` asks, as it is where its layout
/// is one AAC's configurations have here, and otherwise folded into 5.1 with the side pair (or
/// 5.0 without a low-frequency channel), as the E-AC-3 conversion folds such sources. Layouts
/// of fewer channels than that, as quad and 2.1, are refused.
pub(crate) fn fold_and_order(
    channels: Option<u8>,
    speakers: &[u32],
) -> Result<(Option<Downmix>, Vec<usize>), Failure> {
    let refused = || {
        Failure::new(
            4,
            "can't encode: channels other than mono to 5.1, or ones that don't fold into 5.1",
        )
    };
    let to = match channels {
        Some(c) if usize::from(c) > speakers.len() => {
            return Err(Failure::new(
                4,
                "can't encode: fewer channels than asked for",
            ));
        }
        Some(1) if speakers.len() > 1 => Layout::Mono,
        Some(2) if speakers.len() > 2 => Layout::Stereo,
        _ => match layout::of(speakers) {
            Some(order) => return Ok((None, order)),
            None if speakers.iter().all(|&s| s == 0) => return Err(refused()),
            None if speakers.contains(&LFE1) => Layout::Side51,
            None => Layout::Side50,
        },
    };
    let fold = Downmix::new(speakers, to, Levels::DEFAULT, false).map_err(|_| refused())?;
    let order = layout::of(fold.speakers()).ok_or_else(refused)?;
    Ok((Some(fold), order))
}

#[cfg(test)]
mod tests;
