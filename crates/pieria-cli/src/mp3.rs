//! `pieria convert [--threads N] FILE OUT --to mp3 [--bitrate KBPS] [--channels 1|2]
//! [--tag KEY=VALUE]...`: the file's first audio stream as an MP3 file, as Melete's music
//! conversion has ffmpeg make it (`-map 0:a:0 -map_metadata 0 -vn -c:a libmp3lame [-ac 2]
//! -b:a KBPS -f mp3`): an ID3v2.4 tag, an Info frame, then the frames
//! (`docs/decisions/mp3-conversion.md`).

use std::ffi::OsString;
use std::fs::File;
use std::ops::ControlFlow;

use pieria_audio::Audio;
use pieria_core::audio::FloatBlock;
use pieria_core::{Error, Limits, Threads};
use pieria_downmix::{Downmix, Layout, Levels};
use pieria_mp3::Encoder;
use pieria_mp3::encoder::{Rate, Settings};
use pieria_resample::Resampler;

use crate::cut::whole;
use crate::input::open_audio;
#[cfg(test)]
use crate::open;
use crate::{Failure, USAGE, failure, write_output};

mod id3;
mod output;

use output::Output;

/// What the command was asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Options {
    pub(crate) input: OsString,
    pub(crate) output: OsString,
    /// kbit/s, or LAME's default for the channels and rate.
    pub(crate) bit_rate: Option<u32>,
    /// 1 or 2, or the source's (two where it has more).
    pub(crate) channels: Option<u8>,
    pub(crate) tags: Vec<(String, String)>,
    /// Whether to copy the source's tags first (`--copy-tags`).
    pub(crate) copy_tags: bool,
    pub(crate) threads: Threads,
}

/// Whether `convert`'s arguments (those after it) ask for MP3, which this module makes.
pub(crate) fn wanted(args: &[OsString]) -> bool {
    args.windows(2)
        .any(|w| matches!(w, [to, f] if to == "--to" && f == "mp3"))
}

/// Reads the arguments after `convert`; `None` if they don't make sense.
pub(crate) fn options(args: &[OsString]) -> Option<Options> {
    let mut positional = Vec::new();
    let mut o = Options {
        input: OsString::new(),
        output: OsString::new(),
        bit_rate: None,
        channels: None,
        tags: Vec::new(),
        copy_tags: false,
        // Measured once the arguments are known to be good: `Threads::free` takes 50 ms.
        threads: Threads::ONE,
    };
    let mut to = None;
    let mut given = None;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let mut value = || args.next().and_then(|v| v.to_str());
        match arg.to_str() {
            Some("--to") => to = Some(value()?),
            Some("--bitrate") => o.bit_rate = Some(value()?.parse().ok().filter(|&k| k > 0)?),
            Some("--channels") => {
                o.channels = Some(value()?.parse().ok().filter(|c| (1..=2).contains(c))?)
            }
            Some("--tag") => {
                let (key, value) = value()?.split_once('=')?;
                o.tags.push((key.to_owned(), value.to_owned()));
            }
            Some("--copy-tags") => o.copy_tags = true,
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
    (o.input, o.output) = (input.clone(), output.clone());
    if to? != "mp3" {
        return None;
    }
    o.threads = given.unwrap_or_else(crate::locked::free_threads);
    Some(o)
}

/// Runs the command on its arguments.
pub(crate) fn run(args: &[OsString]) -> Result<(), Failure> {
    let o = options(args).ok_or(Failure::new(2, USAGE.trim_end()))?;
    let source = open_audio(&o.input)?;
    // Read too, as the Info frame and the tag are filled in at the end.
    let options = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(true)
        .clone();
    write_output(&o.output, &options, |created| convert(&o, &source, created))
}

/// Converts `source` as `o` asks into the file `created`.
fn convert(o: &Options, source: &File, created: File) -> Result<(), Failure> {
    let limits = Limits::default();
    let given = crate::convert::tags::Given {
        copy: o.copy_tags,
        tags: o.tags.clone(),
    };
    let mut out = Output::new(created, &given.with_source(source, &limits)?);
    let mut job: Option<Job> = None;
    let mut refused: Option<Failure> = None;
    let decoded =
        pieria_audio::each_block_threaded(source, None, &limits, o.threads, |audio, speakers| {
            let job = match &mut job {
                Some(job) => job,
                None => match Job::new(o, audio, speakers, &limits, &mut out) {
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
        whole(source, &limits)?;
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
    let (settings, samples) = finished.map_err(failure)?;
    out.end(&settings, samples)
}

/// The sample rates MP3 has.
const RATES: [u32; 9] = [
    8000, 11_025, 12_000, 16_000, 22_050, 24_000, 32_000, 44_100, 48_000,
];

/// The rate a source of `rate` is encoded at: the nearest MP3 has (the lower of two as near), as
/// ffmpeg picked for LAME at every rate tried.
fn rate_for(rate: u32) -> u32 {
    RATES
        .iter()
        .copied()
        .min_by_key(|&r| (r.abs_diff(rate), r))
        .unwrap_or(44_100)
}

/// The constant bit rate `kbps` asks for at `settings`' rate: the nearest the version has (the
/// lower of two as near), at most 64 kbit/s at MPEG-2.5's rates, as LAME takes it.
fn bit_rate_for(settings: &Settings, kbps: u32) -> u32 {
    let most = if settings.sample_rate < 16_000 {
        64_000
    } else {
        u32::MAX
    };
    let wanted = kbps.saturating_mul(1000);
    settings
        .bit_rates()
        .filter(|&b| b <= most)
        .min_by_key(|&b| (b.abs_diff(wanted), b))
        .unwrap_or(128_000)
}

/// The encoding under way: the channels folded where asked or needed, resampled where the rate
/// isn't one MP3 has, encoded and written.
struct Job {
    encoder: Encoder,
    resampler: Option<Resampler>,
    fold: Option<Downmix>,
    /// The block as floats, planar, and integers folded.
    planar: Vec<f32>,
    ints: Vec<i32>,
    /// The source's channels, rate and whether it holds integers, from its first block.
    shape: (u8, u32, bool),
}

/// A block's channels, rate and whether it holds integers.
fn shape(audio: &Audio<'_>) -> (u8, u32, bool) {
    match audio {
        Audio::Int(b) => (b.channels, b.sample_rate, true),
        Audio::Float(b) => (b.channels, b.sample_rate, false),
    }
}

impl Job {
    fn new(
        o: &Options,
        audio: &Audio<'_>,
        speakers: &[u32],
        limits: &Limits,
        out: &mut Output,
    ) -> Result<Self, Failure> {
        let (channels, rate) = match audio {
            Audio::Int(b) => (b.channels, b.sample_rate),
            Audio::Float(b) => (b.channels, b.sample_rate),
        };
        // More than two channels fold into stereo, as ffmpeg folds them for LAME, in integers
        // scaled so no output passes full scale where the source holds integers.
        let target = o.channels.unwrap_or(channels.min(2));
        if channels < target {
            return Err(Failure::new(
                4,
                "can't encode: fewer channels than asked for",
            ));
        }
        let fold = (channels > target)
            .then(|| {
                let layout = if target == 1 {
                    Layout::Mono
                } else {
                    Layout::Stereo
                };
                let integers = matches!(audio, Audio::Int(_));
                Downmix::new(speakers, layout, Levels::DEFAULT, integers).map_err(failure)
            })
            .transpose()?;
        let mut settings = Settings::new(rate_for(rate), target);
        if let Some(kbps) = o.bit_rate {
            settings.rate = Rate::Constant(bit_rate_for(&settings, kbps));
        }
        let encoder = Encoder::with_threads(settings, limits, o.threads).map_err(failure)?;
        let resampler = (rate != settings.sample_rate)
            .then(|| Resampler::new(rate, settings.sample_rate, target, limits))
            .transpose()
            .map_err(failure)?;
        out.start(&settings)?;
        Ok(Self {
            encoder,
            resampler,
            fold,
            planar: Vec::new(),
            ints: Vec::new(),
            shape: shape(audio),
        })
    }

    /// `audio` folded where it is to be, as floats, planar, in `planar`; gives its channels.
    fn planar(&mut self, audio: &Audio<'_>) -> usize {
        let len = audio.len();
        self.planar.clear();
        match (&self.fold, audio) {
            (Some(fold), Audio::Int(b)) => {
                let depth = fold.integers(b, &mut self.ints);
                let folded = pieria_core::audio::Block {
                    sample_rate: b.sample_rate,
                    bits_per_sample: depth,
                    channels: fold.channels() as u8,
                    len,
                    samples: &self.ints,
                };
                for c in 0..fold.channels() {
                    self.planar
                        .extend(folded.channel_f32(c).into_iter().flatten());
                }
                fold.channels()
            }
            (Some(fold), Audio::Float(b)) => {
                fold.floats(b, &mut self.planar);
                fold.channels()
            }
            (None, Audio::Int(b)) => {
                for c in 0..usize::from(b.channels) {
                    self.planar.extend(b.channel_f32(c).into_iter().flatten());
                }
                usize::from(b.channels)
            }
            (None, Audio::Float(b)) => {
                let all = b.samples.get(..len * usize::from(b.channels));
                self.planar.extend_from_slice(all.unwrap_or_default());
                usize::from(b.channels)
            }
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
        let channels = self.planar(audio);
        if self.planar.len() != len * channels {
            return Err(Error::Invalid {
                at: 0,
                what: "a block with fewer samples than it says",
            });
        }
        let rate = match audio {
            Audio::Int(b) => b.sample_rate,
            Audio::Float(b) => b.sample_rate,
        };
        let block = FloatBlock {
            sample_rate: rate,
            channels: channels as u8,
            len,
            samples: &self.planar,
        };
        let encoder = &mut self.encoder;
        let mut each = |frame: &[u8]| out.frame(frame);
        match &mut self.resampler {
            Some(r) => r.push(&block, &mut |b| encoder.push(&b, &mut each)),
            None => encoder.push(&block, &mut each),
        }
    }

    /// Encodes what the resampler and the encoder still hold; gives the settings and the
    /// samples per channel the encoder was given.
    fn finish(mut self, out: &mut Output) -> Result<(Settings, u64), Error> {
        let encoder = &mut self.encoder;
        if let Some(r) = &mut self.resampler {
            r.finish(&mut |b| encoder.push(&b, |frame| out.frame(frame)))?;
        }
        let settings = *self.encoder.settings();
        let summary = self.encoder.finish(|frame| out.frame(frame))?;
        Ok((settings, summary.samples))
    }
}

#[cfg(test)]
mod tests;
