//! `pieria convert [--threads N] FILE OUT --to eac3|ac3 [--stream N] [--bitrate KBPS]
//! [--dialnorm DB] [--format raw|mp4]`: an audio stream, decoded, encoded to E-AC-3 or AC-3 and
//! written to OUT as a raw stream or in an MP4 file (`docs/decisions/command-line.md`).

use std::ffi::OsString;
use std::fs::File;
use std::io::{BufWriter, Write as _};
use std::ops::ControlFlow;

use pieria_ac3::{Encoder, Kind, Settings};
use pieria_audio::Audio;
use pieria_core::audio::FloatBlock;
use pieria_core::{Error, Limits, Threads};
use pieria_downmix::{Downmix, Layout as DownmixLayout, Levels};
use pieria_probe::speakers::LFE1;
use pieria_resample::Resampler;

use crate::cut::whole;
use crate::input::open_audio;
use crate::m4a::M4a;
#[cfg(test)]
use crate::open;
use crate::{Failure, USAGE, failure};

mod layout;
mod mp4;

/// What the command was asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Options {
    pub(crate) input: OsString,
    pub(crate) output: OsString,
    pub(crate) stream: Option<usize>,
    pub(crate) kind: Kind,
    /// Bits per second, or the default for the channels.
    pub(crate) bit_rate: Option<u32>,
    pub(crate) dialnorm: u8,
    pub(crate) mp4: bool,
    pub(crate) threads: Threads,
}

/// Whether `convert`'s arguments (those after it) ask for E-AC-3 or AC-3, which this module
/// makes, rather than what `convert` itself does.
pub(crate) fn wanted(args: &[OsString]) -> bool {
    args.windows(2)
        .any(|w| matches!(w, [to, f] if to == "--to" && (f == "eac3" || f == "ac3")))
}

/// Reads the arguments after `convert`; `None` if they don't make sense.
pub(crate) fn options(args: &[OsString]) -> Option<Options> {
    let mut positional = Vec::new();
    let mut kind = None;
    let mut given = None;
    let mut o = Options {
        input: OsString::new(),
        output: OsString::new(),
        stream: None,
        kind: Kind::Eac3,
        bit_rate: None,
        dialnorm: 31,
        mp4: false,
        // Measured once the arguments are known to be good: `Threads::free` takes 50 ms.
        threads: Threads::ONE,
    };
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let mut value = || args.next().and_then(|v| v.to_str());
        match arg.to_str() {
            Some("--to") => {
                kind = Some(match value()? {
                    "eac3" => Kind::Eac3,
                    "ac3" => Kind::Ac3,
                    _ => return None,
                })
            }
            Some("--stream") => o.stream = Some(value()?.parse().ok()?),
            Some("--bitrate") => {
                o.bit_rate = Some(value()?.parse::<u32>().ok()?.checked_mul(1000)?)
            }
            Some("--dialnorm") => {
                o.dialnorm = value()?.parse().ok().filter(|d| (1..=31).contains(d))?
            }
            Some("--format") => {
                o.mp4 = match value()? {
                    "raw" => false,
                    "mp4" => true,
                    _ => return None,
                }
            }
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
    (o.input, o.output, o.kind) = (input.clone(), output.clone(), kind?);
    o.threads = given.unwrap_or_else(crate::locked::free_threads);
    Some(o)
}

/// Runs the command on its arguments.
pub(crate) fn run(args: &[OsString]) -> Result<(), Failure> {
    let o = options(args).ok_or(Failure::new(2, USAGE.trim_end()))?;
    let file = open_audio(&o.input)?;
    // Read too, as an MP4 file's frames move up once its movie box is known.
    let created = crate::locked::open_output(
        o.output.as_ref(),
        File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true),
    )
    .map_err(|e| Failure::new(1, format!("can't create the output: {}", e.kind())))?;
    let mut out = if o.mp4 {
        Output::Mp4(mp4::Writer::new(M4a::new(created)?))
    } else {
        Output::Raw(BufWriter::with_capacity(1 << 20, created), None)
    };
    let mut job: Option<Job> = None;
    // Why the job couldn't be set up, once the first block showed what the stream is.
    let mut refused: Option<Refused> = None;
    let limits = Limits::default();
    let decoded = pieria_audio::each_block_threaded(
        &file,
        o.stream,
        &limits,
        o.threads,
        |audio, speakers| {
            let job = match &mut job {
                Some(job) => job,
                None => match Job::new(&o, audio, speakers, &limits, &mut out) {
                    Ok(made) => job.insert(made),
                    Err(why) => {
                        let what = why.what;
                        refused = Some(why);
                        return Err(Error::Unsupported { at: 0, what });
                    }
                },
            };
            job.push(audio, &mut out)?;
            Ok(ControlFlow::Continue(()))
        },
    );
    if decoded.is_ok() {
        whole(&file, &limits)?;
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
    if let Some(Refused { code, what }) = refused {
        return Err(Failure::new(code, format!("can't encode: {what}")));
    }
    let fed = finished.map_err(failure)?;
    out.end(fed)
}

/// Where the frames go: a raw stream, with why writing it failed if it did, or an MP4 file.
enum Output {
    Raw(BufWriter<File>, Option<std::io::ErrorKind>),
    Mp4(mp4::Writer),
}

impl Output {
    /// Writes a frame; a failure is kept for `run` to report, and stops the job.
    fn write(&mut self, frame: &[u8]) -> Result<(), Error> {
        match self {
            Output::Raw(file, failed) => file.write_all(frame).map_err(|e| {
                *failed = Some(e.kind());
                Error::Thread
            }),
            Output::Mp4(w) => w.frame(frame),
        }
    }

    /// Why writing failed, if it did.
    fn failure(&mut self) -> Option<Failure> {
        match self {
            Output::Raw(_, failed) => {
                failed.map(|kind| Failure::new(1, format!("can't write the output: {kind}")))
            }
            Output::Mp4(w) => w.failure(),
        }
    }

    /// Ends the file, whose encoder was given `fed` samples per channel.
    fn end(self, fed: u64) -> Result<(), Failure> {
        match self {
            Output::Raw(mut file, _) => file
                .flush()
                .map_err(|e| Failure::new(1, format!("can't write the output: {}", e.kind()))),
            Output::Mp4(w) => w.finish(fed),
        }
    }
}

/// The block's sample rate.
fn rate_of(audio: &Audio<'_>) -> u32 {
    match audio {
        Audio::Int(b) => b.sample_rate,
        Audio::Float(b) => b.sample_rate,
    }
}

/// Why a job couldn't be set up: a layout AC-3 has no place for (status 4, as for any stream
/// Pieria doesn't handle), or settings the encoder refuses, such as a bit rate AC-3 doesn't
/// have (status 2, the arguments' fault).
struct Refused {
    code: u8,
    what: &'static str,
}

/// The encoding under way: the channels put in the encoder's order, resampled where the rate
/// isn't one the format has, encoded and written.
struct Job {
    encoder: Encoder,
    /// For each of the encoder's channels, the source channel it takes.
    order: Vec<usize>,
    resampler: Option<Resampler>,
    /// The source's channels in the encoder's order, planar.
    planar: Vec<f32>,
    /// The fold into 5.1 a source AC-3 has no layout for takes, and room for its input and
    /// output, planar.
    fold: Option<Downmix>,
    folded: Vec<f32>,
    all: Vec<f32>,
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
    ) -> Result<Self, Refused> {
        let refused_layout = Refused {
            code: 4,
            what: "channels other than mono to 5.1, or ones that don't fold into 5.1",
        };
        // Sources AC-3 has no layout for fold into 5.1 with the side pair, as ffmpeg folds them.
        let (layout, order, fold) = match layout::of(speakers) {
            Some((layout, order)) => (layout, order, None),
            None => {
                // Without speakers, only 7 and 8 channels fold, taken as 6.1 and 7.1, as ffmpeg
                // takes them; other counts it takes as layouts AC-3 has.
                let unknown = speakers.iter().all(|&s| s == 0);
                if unknown && !(7..=8).contains(&speakers.len()) {
                    return Err(refused_layout);
                }
                let to = if speakers.contains(&LFE1) || (unknown && speakers.len() >= 7) {
                    DownmixLayout::Side51
                } else {
                    DownmixLayout::Side50
                };
                let fold = Downmix::new(speakers, to, Levels::DEFAULT, false)
                    .map_err(|_| refused_layout)?;
                let (layout, order) = layout::of(fold.speakers()).ok_or(Refused {
                    code: 4,
                    what: "channels that don't fold into 5.1",
                })?;
                (layout, order, Some(fold))
            }
        };
        let rate = rate_of(audio);
        let target = layout::rate_for(rate);
        let mut settings = Settings::new(o.kind, target, layout);
        settings.dialnorm = o.dialnorm;
        if let Some(bit_rate) = o.bit_rate {
            settings.bit_rate = bit_rate;
        }
        let refused = |e: Error| match e {
            Error::Invalid { what, .. } | Error::Unsupported { what, .. } => {
                Refused { code: 2, what }
            }
            _ => Refused {
                code: 5,
                what: "the memory the job needs is past the limits",
            },
        };
        let encoder = Encoder::with_threads(settings, limits, o.threads).map_err(refused)?;
        let channels = layout.channels() as u8;
        let resampler = (rate != target)
            .then(|| Resampler::new(rate, target, channels, limits))
            .transpose()
            .map_err(refused)?;
        if let Output::Mp4(w) = out {
            w.start(&settings);
        }
        Ok(Self {
            encoder,
            order,
            resampler,
            planar: Vec::new(),
            fold,
            folded: Vec::new(),
            all: Vec::new(),
            fed: 0,
        })
    }

    /// Encodes `audio`, writing the frames it completes to `out`.
    fn push(&mut self, audio: &Audio<'_>, out: &mut Output) -> Result<(), Error> {
        let len = audio.len();
        self.planar.clear();
        if let Some(fold) = &self.fold {
            // Every channel as floats, folded, then in the encoder's order.
            let channels = match audio {
                Audio::Int(b) => b.channels,
                Audio::Float(b) => b.channels,
            };
            self.all.clear();
            for c in 0..usize::from(channels) {
                match audio {
                    // Extending from the iterator itself, not an `Option` flattened, lets the
                    // copy know its length.
                    Audio::Int(b) => {
                        if let Some(samples) = b.channel_f32(c) {
                            self.all.extend(samples);
                        }
                    }
                    Audio::Float(b) => self.all.extend_from_slice(b.channel(c).unwrap_or_default()),
                }
            }
            let all = FloatBlock {
                sample_rate: rate_of(audio),
                channels,
                len,
                samples: &self.all,
            };
            fold.floats(&all, &mut self.folded);
            for &source in &self.order {
                let at = source * len;
                self.planar
                    .extend_from_slice(self.folded.get(at..at + len).unwrap_or_default());
            }
        } else {
            for &source in &self.order {
                match audio {
                    Audio::Int(b) => {
                        if let Some(samples) = b.channel_f32(source) {
                            self.planar.extend(samples);
                        }
                    }
                    Audio::Float(b) => self
                        .planar
                        .extend_from_slice(b.channel(source).unwrap_or_default()),
                }
            }
        }
        if self.planar.len() != len * self.order.len() {
            return Err(Error::Invalid {
                at: 0,
                what: "a block with fewer samples than it says",
            });
        }
        let block = FloatBlock {
            sample_rate: rate_of(audio),
            channels: self.order.len() as u8,
            len,
            samples: &self.planar,
        };
        let encoder = &mut self.encoder;
        let fed = &mut self.fed;
        let mut each = |frame: &[u8]| out.write(frame);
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

    /// Encodes what the resampler and the encoder still hold, and gives the samples per
    /// channel the encoder was given.
    fn finish(mut self, out: &mut Output) -> Result<u64, Error> {
        let encoder = &mut self.encoder;
        let fed = &mut self.fed;
        if let Some(r) = &mut self.resampler {
            r.finish(&mut |b| {
                *fed += b.len as u64;
                encoder.push(&b, |frame| out.write(frame))
            })?;
        }
        self.encoder.finish(|frame| out.write(frame))?;
        Ok(self.fed)
    }
}

#[cfg(test)]
mod tests;
