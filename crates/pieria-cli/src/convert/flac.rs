//! `pieria convert [--threads N] FILE OUT --to flac [--channels 1|2] [--copy-tags]
//! [--tag KEY=VALUE]...`: the file's first audio stream as a FLAC file, as Melete's music
//! conversion has ffmpeg make it (`-map 0:a:0 -map_metadata 0 -vn -c:a flac [-ac 2] -f flac`),
//! with the source's tags where asked and those the host gives (`docs/decisions/flac-conversion.md`).

use std::ffi::OsString;
use std::fs::File;
use std::io::{BufWriter, Seek, SeekFrom, Write};
use std::ops::ControlFlow;

use pieria_audio::Audio;
use pieria_core::audio::Block;
use pieria_core::{Error, Limits, Threads};
use pieria_downmix::Levels;
use pieria_flac::{Encoder, STREAMINFO_AT, Settings, file_header, stream_info_block};

use super::mixing::{self, Mixing};
use super::samples::{Shape, convert};
use super::tags::{Given, vorbis_names};
use crate::cut::whole;
use crate::input::open_audio;
use crate::{Failure, USAGE, failure};

/// Whether `convert`'s arguments (those after it) ask for FLAC, which this module makes.
pub(crate) fn wanted(args: &[OsString]) -> bool {
    args.windows(2)
        .any(|w| matches!(w, [to, f] if to == "--to" && f == "flac"))
}

/// What the command was asked for.
pub(crate) struct Options {
    pub(crate) input: OsString,
    pub(crate) output: OsString,
    threads: Threads,
    mixing: Option<Mixing>,
    given: Given,
}

/// Reads the arguments after `convert`; `None` if they don't make sense.
pub(crate) fn options(args: &[OsString]) -> Option<Options> {
    let mut positional = Vec::new();
    let (mut threads, mut mixing, mut to) = (None, None, None);
    let mut given = Given::default();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let mut value = || args.next().and_then(|v| v.to_str());
        match arg.to_str() {
            Some("--to") => to = Some(value()?),
            Some("--channels") => {
                let layout = mixing::layout(value()?).filter(|l| l.speakers().len() <= 2)?;
                mixing = Some(Mixing::new(layout, Levels::DEFAULT));
            }
            Some("--copy-tags") => given.copy = true,
            Some("--tag") => {
                let (key, value) = value()?.split_once('=')?;
                given.tags.push((key.to_owned(), value.to_owned()));
            }
            Some("--threads") => {
                threads = Some(Threads::new(value()?.parse().ok().filter(|&n| n > 0)?));
            }
            Some(flag) if flag.starts_with("--") => return None,
            _ => positional.push(arg.clone()),
        }
    }
    let [input, output] = positional.as_slice() else {
        return None;
    };
    if to? != "flac" {
        return None;
    }
    Some(Options {
        input: input.clone(),
        output: output.clone(),
        threads: threads.unwrap_or_else(crate::locked::free_threads),
        mixing,
        given,
    })
}

/// Runs the command on its arguments (those after `convert`).
pub(crate) fn run(args: &[OsString]) -> Result<(), Failure> {
    let mut o = options(args).ok_or(Failure::new(2, USAGE.trim_end()))?;
    let source = open_audio(&o.input)?;
    let limits = Limits::default();
    let tags = vorbis_names(&o.given.with_source(&source, &limits)?);
    let file = crate::locked::create(&o.output)
        .map_err(|e| Failure::new(1, format!("can't create the output: {}", e.kind())))?;
    let mut out = BufWriter::with_capacity(1 << 20, file);
    let mut job: Option<Job> = None;
    let mut failed: Option<Failure> = None;
    let decoded =
        pieria_audio::each_block_threaded(&source, None, &limits, o.threads, |audio, speakers| {
            let step = fold(o.mixing.as_mut(), audio, speakers).and_then(|folded| {
                let (audio, speakers) = match &folded {
                    Some((a, s)) => (a, *s),
                    None => (audio, speakers),
                };
                let job = match &mut job {
                    Some(job) => job,
                    None => job.insert(Job::start((audio, speakers), &tags, o.threads, &mut out)?),
                };
                job.push(audio, &mut out)
            });
            Ok(match step {
                Ok(()) => ControlFlow::Continue(()),
                Err(f) => {
                    failed = Some(f);
                    ControlFlow::Break(())
                }
            })
        });
    if let Some(f) = failed {
        return Err(f);
    }
    decoded.map_err(failure)?;
    whole(&source, &limits)?;
    let job = job.ok_or_else(|| {
        failure(Error::Unsupported {
            at: 0,
            what: "an audio stream without samples",
        })
    })?;
    job.finish(out)
}

/// The encoding under way.
struct Job {
    encoder: Encoder,
    /// The stream's shape after folding, as FLAC holds it.
    shape: Shape,
    /// The block in FLAC's order and bit depth.
    planar: Vec<i32>,
}

impl Job {
    /// The job for a stream whose first block (folded if asked) is `audio`; writes the file's
    /// start, with `tags`. The encoder works on `threads` threads.
    fn start(
        (audio, speakers): (&Audio<'_>, &[u32]),
        tags: &[(String, String)],
        threads: Threads,
        out: &mut BufWriter<File>,
    ) -> Result<Self, Failure> {
        let shape = Shape::flac(audio, speakers)?;
        let settings = Settings::new(shape.sample_rate, shape.channels, shape.depth);
        let encoder =
            Encoder::with_threads(settings, &Limits::default(), threads).map_err(failure)?;
        let names: Vec<(&str, &str)> = tags.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let header = file_header(&encoder.stream_info(), &names, 0).map_err(failure)?;
        out.write_all(&header).map_err(write_failure)?;
        Ok(Self {
            encoder,
            shape,
            planar: Vec::new(),
        })
    }

    /// Converts and encodes one decoded (and folded) block, writing the frames it completes.
    fn push(&mut self, audio: &Audio<'_>, out: &mut BufWriter<File>) -> Result<(), Failure> {
        let (channels, rate, len) = match audio {
            Audio::Int(b) => (b.channels, b.sample_rate, b.len),
            Audio::Float(b) => (b.channels, b.sample_rate, b.len),
        };
        if (channels, rate) != (self.shape.channels, self.shape.sample_rate) {
            return Err(failure(Error::Unsupported {
                at: 0,
                what: "audio whose channels or rate change midway",
            }));
        }
        convert(audio, &self.shape, &mut self.planar);
        let block = Block {
            sample_rate: rate,
            bits_per_sample: self.shape.depth,
            channels,
            len,
            samples: &self.planar,
        };
        let mut wrote = Ok(());
        let pushed = self.encoder.push(&block, |frame| {
            wrote = out.write_all(frame.data);
            wrote.as_ref().map_err(|_| Error::Thread).copied()
        });
        wrote.map_err(write_failure)?;
        pushed.map_err(failure)
    }

    /// Encodes the last frame and writes the final STREAMINFO over the first.
    fn finish(self, mut out: BufWriter<File>) -> Result<(), Failure> {
        let mut wrote = Ok(());
        let info = self.encoder.finish(|frame| {
            wrote = out.write_all(frame.data);
            wrote.as_ref().map_err(|_| Error::Thread).copied()
        });
        wrote.map_err(write_failure)?;
        let info = info.map_err(failure)?;
        let mut file = out
            .into_inner()
            .map_err(|e| write_failure(e.into_error()))?;
        file.seek(SeekFrom::Start(STREAMINFO_AT))
            .and_then(|_| file.write_all(&stream_info_block(&info)))
            .map_err(write_failure)
    }
}

/// `audio` folded down by `mixing`, if asked and needed.
fn fold<'m>(
    mixing: Option<&'m mut Mixing>,
    audio: &Audio<'_>,
    speakers: &[u32],
) -> Result<Option<(Audio<'m>, &'static [u32])>, Failure> {
    match mixing {
        Some(m) => m.apply(audio, speakers),
        None => Ok(None),
    }
}

fn write_failure(e: std::io::Error) -> Failure {
    Failure::new(1, format!("can't write the output: {}", e.kind()))
}
