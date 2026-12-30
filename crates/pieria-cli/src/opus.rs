//! `pieria convert [--threads N] FILE OUT --to opus [--bitrate KBPS] [--channels 1|2]
//! [--copy-tags] [--tag KEY=VALUE]...`: the file's first audio stream as an Ogg Opus file, with
//! the source's tags first where `--copy-tags` asks, as Melete's music
//! conversion has ffmpeg make it (`-map 0:a:0 -map_metadata 0 -vn -c:a libopus [-ac 2]
//! -b:a KBPS -f ogg`), from Pieria's own encoder (`docs/decisions/opus-conversion.md`).

use std::ffi::OsString;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::ops::ControlFlow;

use pieria_audio::Audio;
use pieria_core::audio::FloatBlock;
use pieria_core::{Error, Limits, Threads};
use pieria_downmix::{Downmix, Layout, Levels};
use pieria_opus::encoder::{DELAY, PACKET_SAMPLES, Settings};
use pieria_opus::{Encoder, ogg};
use pieria_resample::Resampler;

use crate::cut::whole;
use crate::input::open_audio;
#[cfg(test)]
use crate::open;
use crate::{Failure, USAGE, failure, write_output};

mod comments;

/// Opus's only coding rate.
const RATE: u32 = 48_000;

/// What the command was asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Options {
    pub(crate) input: OsString,
    pub(crate) output: OsString,
    /// kbit/s, or ffmpeg's default for the channels.
    pub(crate) bit_rate: Option<u32>,
    /// 1 or 2, or the source's (two where it has more).
    pub(crate) channels: Option<u8>,
    pub(crate) tags: Vec<(String, String)>,
    /// Whether to copy the source's tags first (`--copy-tags`).
    pub(crate) copy_tags: bool,
    pub(crate) threads: Threads,
}

/// Whether `convert`'s arguments (those after it) ask for Opus, which this module makes.
pub(crate) fn wanted(args: &[OsString]) -> bool {
    args.windows(2)
        .any(|w| matches!(w, [to, f] if to == "--to" && f == "opus"))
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
        threads: Threads::ONE,
    };
    let mut to = None;
    let mut given = None;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let mut value = || args.next().and_then(|v| v.to_str());
        match arg.to_str() {
            Some("--to") => to = Some(value()?),
            Some("--bitrate") => {
                o.bit_rate = Some(value()?.parse().ok().filter(|k| (6..=510).contains(k))?)
            }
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
    if to? != "opus" {
        return None;
    }
    // Measured only once the arguments are known to be good: `Threads::free` takes 50 ms.
    o.threads = given.unwrap_or_else(crate::locked::free_threads);
    Some(o)
}

/// Runs the command on its arguments.
pub(crate) fn run(args: &[OsString]) -> Result<(), Failure> {
    let mut o = options(args).ok_or(Failure::new(2, USAGE.trim_end()))?;
    let source = open_audio(&o.input)?;
    if o.copy_tags {
        // The source's tags, then those given, each name once with its last value, as the other
        // conversions take them (`docs/decisions/tag-copying.md`).
        let given = crate::convert::tags::Given {
            copy: true,
            tags: std::mem::take(&mut o.tags),
        };
        o.tags = crate::convert::tags::last_wins(&given.with_source(&source, &Limits::default())?);
    }
    let options = File::options()
        .write(true)
        .create(true)
        .truncate(true)
        .clone();
    write_output(&o.output, &options, |created| convert(&o, &source, created))
}

/// Converts `source` as `o` asks into the file `created`.
fn convert(o: &Options, source: &File, created: File) -> Result<(), Failure> {
    let mut out = Output {
        file: BufWriter::with_capacity(1 << 20, created),
        failed: None,
    };
    let mut job: Option<Job> = None;
    let mut refused: Option<Failure> = None;
    let limits = Limits::default();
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
    if let Some(f) = out.failed.take() {
        return Err(f);
    }
    finished.map_err(failure)?;
    out.file
        .flush()
        .map_err(|e| Failure::new(1, format!("can't write the output: {}", e.kind())))
}

/// The file being written; a failure to write is kept here and stops the job.
struct Output {
    file: BufWriter<File>,
    failed: Option<Failure>,
}

impl Output {
    fn write(&mut self, page: &[u8]) -> Result<(), Error> {
        self.file.write_all(page).map_err(|e| {
            self.failed = Some(Failure::new(
                1,
                format!("can't write the output: {}", e.kind()),
            ));
            Error::Thread
        })
    }
}

/// The encoding under way: the channels folded where asked or needed, resampled to 48 kHz
/// where the source isn't, encoded and put in Ogg pages.
struct Job {
    encoder: Encoder,
    writer: ogg::Writer,
    resampler: Option<Resampler>,
    fold: Option<Downmix>,
    /// The block as floats, planar.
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
        let (channels, rate, integers) = shape(audio);
        let target = o.channels.unwrap_or(channels.min(2));
        if channels < target {
            return Err(Failure::new(
                4,
                "can't encode: fewer channels than asked for",
            ));
        }
        // More than two channels fold into stereo, as ffmpeg folds them for libopus here.
        let fold = (channels > target)
            .then(|| {
                let layout = if target == 1 {
                    Layout::Mono
                } else {
                    Layout::Stereo
                };
                Downmix::new(speakers, layout, Levels::DEFAULT, integers).map_err(failure)
            })
            .transpose()?;
        let default = if target == 1 { 64 } else { 96 };
        let settings = Settings {
            channels: target,
            bitrate: o.bit_rate.unwrap_or(default) * 1000,
        };
        let encoder = Encoder::new(settings, limits).map_err(failure)?;
        let resampler = (rate != RATE)
            .then(|| Resampler::new(rate, RATE, target, limits))
            .transpose()
            .map_err(failure)?;
        let head = ogg::opus_head(target, DELAY as u16, rate);
        let tags = ogg::opus_tags("Pieria", &comments::comments(&o.tags));
        let writer = ogg::Writer::new(&head, &tags, |page| out.write(page)).map_err(failure)?;
        Ok(Self {
            encoder,
            writer,
            resampler,
            fold,
            planar: Vec::new(),
            ints: Vec::new(),
            shape: (channels, rate, integers),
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

    /// Encodes `audio`, writing the pages it completes to `out`.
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
        let block = FloatBlock {
            sample_rate: self.shape.1,
            channels: channels as u8,
            len,
            samples: &self.planar,
        };
        let (encoder, writer) = (&mut self.encoder, &mut self.writer);
        let mut each =
            |packet: &[u8], _| writer.packet(packet, PACKET_SAMPLES as u64, |page| out.write(page));
        match &mut self.resampler {
            Some(r) => r.push(&block, &mut |b| encoder.push(&b, &mut each)),
            None => encoder.push(&block, &mut each),
        }
    }

    /// Encodes what the resampler and the encoder still hold, and ends the stream at the
    /// samples given, so it decodes to exactly them.
    fn finish(mut self, out: &mut Output) -> Result<(), Error> {
        let (encoder, writer) = (&mut self.encoder, &mut self.writer);
        let mut each =
            |packet: &[u8], _| writer.packet(packet, PACKET_SAMPLES as u64, |page| out.write(page));
        if let Some(r) = &mut self.resampler {
            r.finish(&mut |b| encoder.push(&b, &mut each))?;
        }
        let summary = self.encoder.finish(|packet, _| {
            self.writer
                .packet(packet, PACKET_SAMPLES as u64, |page| out.write(page))
        })?;
        self.writer
            .finish(DELAY as u64 + summary.samples, |page| out.write(page))
    }
}

#[cfg(test)]
mod tests;
