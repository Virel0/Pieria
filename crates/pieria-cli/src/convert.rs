//! `pieria convert [--threads N] FILE OUT --to alac [--tag KEY=VALUE]...`: the file's first
//! audio stream as ALAC in an M4A file, as Melete's music conversion has ffmpeg make it
//! (`-map 0:a:0 -map_metadata 0 -vn -c:a alac -movflags +faststart -f ipod`), with the tags the
//! host gives (`docs/decisions/audio-conversion.md`).

use std::ffi::OsString;
use std::fs::File;
use std::ops::ControlFlow;

use pieria_alac::{Encoder, FRAME_LENGTH, Settings};
use pieria_audio::Audio;
use pieria_core::audio::Block;
use pieria_core::{Error, Limits, Threads};
use pieria_downmix::{Layout, Levels};
use pieria_fmp4::{AudioCodec, SampleEntry, Tag, TrackSetup};

use crate::cut::whole;
use crate::input::open_audio;
use crate::m4a::M4a;
use crate::{Failure, USAGE, failure};

pub(crate) mod compressing;
pub(crate) mod flac;
pub(crate) mod mixing;
pub(crate) mod samples;
pub(crate) mod tags;

use compressing::Compressing;
use mixing::Mixing;
use samples::{Shape, convert};

/// What to do, from the arguments.
pub(crate) struct Options {
    pub(crate) input: OsString,
    pub(crate) output: OsString,
    threads: Threads,
    tags: Vec<Tag>,
    /// The tags given, and whether to copy the source's first.
    given: tags::Given,
    mixing: Option<Mixing>,
    compressing: Option<Compressing>,
}

/// Runs the command on its arguments (those after `convert`).
pub(crate) fn run(args: &[OsString]) -> Result<(), Failure> {
    let mut options = parse(args)?;
    let source = open_audio(&options.input)?;
    if options.given.copy {
        options.tags = tags::tags(&options.given.with_source(&source, &Limits::default())?);
    }
    // Read too, as the frames move up once the movie box is known.
    let out = crate::locked::open_output(
        options.output.as_ref(),
        File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true),
    )
    .map_err(|e| Failure::new(1, format!("can't create the output: {}", e.kind())))?;
    let mut job = Job {
        m4a: M4a::new(out)?,
        threads: options.threads,
        started: None,
        failed: None,
        planar: Vec::new(),
        mixing: options.mixing,
        compressing: options.compressing,
    };
    let limits = Limits::default();
    pieria_audio::each_block_threaded(
        &source,
        None,
        &limits,
        options.threads,
        |audio, speakers| {
            Ok(match job.block(audio, speakers) {
                Ok(()) => ControlFlow::Continue(()),
                Err(f) => {
                    job.failed = Some(f);
                    ControlFlow::Break(())
                }
            })
        },
    )
    .map_err(failure)?;
    if job.failed.is_none() {
        whole(&source, &limits)?;
    }
    job.finish(&options.tags)
}

/// Reads the arguments after `convert`.
pub(crate) fn parse(args: &[OsString]) -> Result<Options, Failure> {
    let usage = || Failure::new(2, USAGE.trim_end());
    let mut threads = None;
    let mut rest = args;
    if let [flag, count, more @ ..] = rest
        && flag == "--threads"
    {
        let count = count
            .to_str()
            .and_then(|s| s.parse().ok())
            .filter(|&n| n > 0)
            .ok_or_else(usage)?;
        threads = Some(Threads::new(count));
        rest = more;
    }
    let [input, output, to, format, more @ ..] = rest else {
        return Err(usage());
    };
    if to != "--to" {
        return Err(usage());
    }
    if format != "alac" {
        return Err(Failure::new(4, "pieria converts to alac only"));
    }
    let mut given = Vec::new();
    let (mut to, mut levels, mut compressing) = (None, None, None);
    // `--copy-tags` alone takes no value.
    let copy_tags = more.iter().any(|a| a == "--copy-tags");
    let rest: Vec<OsString> = more
        .iter()
        .filter(|a| *a != "--copy-tags")
        .cloned()
        .collect();
    let mut more = rest.as_slice();
    while let [flag, value, after @ ..] = more {
        let value = value.to_str().ok_or_else(usage)?;
        if flag == "--tag" {
            let (key, value) = value.split_once('=').ok_or_else(usage)?;
            given.push((key.to_owned(), value.to_owned()));
        } else if flag == "--channels" {
            to = Some(mixing::layout(value).ok_or_else(usage)?);
        } else if flag == "--compress" {
            let settings = pieria_compress::parse(value).ok_or_else(usage)?;
            compressing = Some(Compressing::new(settings));
        } else if flag == "--levels" {
            levels = Some(mixing::levels(value).ok_or_else(usage)?);
        } else {
            return Err(usage());
        }
        more = after;
    }
    // Levels set the stereo downmix's.
    let mixing = match (to, levels) {
        (None, None) => None,
        (Some(to), levels) => Some(Mixing::new(to, levels.unwrap_or(Levels::DEFAULT))),
        (None, Some(levels)) => Some(Mixing::new(Layout::Stereo, levels)),
    };
    if !more.is_empty() {
        return Err(usage());
    }
    Ok(Options {
        input: input.clone(),
        output: output.clone(),
        threads: threads.unwrap_or_else(crate::locked::free_threads),
        tags: tags::tags(&given),
        given: tags::Given {
            copy: copy_tags,
            tags: given,
        },
        mixing,
        compressing,
    })
}

/// The stream's shape and its encoder, once the first block has come.
struct Started {
    shape: Shape,
    encoder: Encoder,
}

/// The conversion as it goes.
struct Job {
    m4a: M4a,
    threads: Threads,
    started: Option<Started>,
    failed: Option<Failure>,
    /// The block in ALAC's channel order and bit depth.
    planar: Vec<i32>,
    /// The fold-down asked for.
    mixing: Option<Mixing>,
    /// The compressor asked for.
    compressing: Option<Compressing>,
}

impl Job {
    /// Converts and encodes one decoded block, writing the frames it completes.
    fn block(&mut self, audio: &Audio<'_>, speakers: &[u32]) -> Result<(), Failure> {
        let compressed = match &mut self.compressing {
            Some(c) => Some(c.apply(audio, speakers, self.mixing.as_mut())?),
            None => None,
        };
        let mixed = match (&compressed, &mut self.mixing) {
            (None, Some(mixing)) => mixing.apply(audio, speakers)?,
            _ => None,
        };
        let (audio, speakers) = match (&compressed, &mixed) {
            (Some((c, s)), _) => (c, *s),
            (None, Some((mixed, out))) => (mixed, *out),
            (None, None) => (audio, speakers),
        };
        let shape = Shape::of(audio, speakers)?;
        let started = match &mut self.started {
            Some(started) if started.shape == shape => started,
            Some(_) => {
                return Err(unsupported("audio whose channels or rate change midway"));
            }
            None => {
                let settings = Settings::new(shape.sample_rate, shape.channels, shape.depth);
                let encoder = Encoder::with_threads(settings, self.threads, &Limits::default())
                    .map_err(failure)?;
                self.started.insert(Started { shape, encoder })
            }
        };
        convert(audio, &started.shape, &mut self.planar);
        let shape = &started.shape;
        let block = Block {
            sample_rate: shape.sample_rate,
            bits_per_sample: shape.depth,
            channels: shape.channels,
            len: audio.len(),
            samples: &self.planar,
        };
        let m4a = &mut self.m4a;
        let mut failed = None;
        let pushed = started.encoder.push(&block, |frame| {
            m4a.frame(frame.data).map_err(|f| {
                failed = Some(f);
                Error::Thread
            })
        });
        match (failed, pushed) {
            (Some(f), _) => Err(f),
            (None, result) => result.map_err(failure),
        }
    }

    /// Encodes the last frame and writes the movie box.
    fn finish(mut self, tags: &[Tag]) -> Result<(), Failure> {
        if let Some(f) = self.failed {
            return Err(f);
        }
        let Some(Started { shape, encoder }) = self.started else {
            return Err(failure(Error::Unsupported {
                at: 0,
                what: "an audio stream without samples",
            }));
        };
        let m4a = &mut self.m4a;
        let mut last = FRAME_LENGTH;
        let mut failed = None;
        let config = encoder.finish(|frame| {
            last = frame.samples;
            m4a.frame(frame.data).map_err(|f| {
                failed = Some(f);
                Error::Thread
            })
        });
        let config = match (failed, config) {
            (Some(f), _) => return Err(f),
            (None, result) => result.map_err(failure)?,
        };
        let track = TrackSetup {
            id: 1,
            timescale: shape.sample_rate,
            language: None,
            entry: SampleEntry::Audio {
                sample_rate: shape.sample_rate,
                channels: u16::from(shape.channels),
                sample_size: u16::from(shape.depth),
                codec: AudioCodec::Alac {
                    config: config.atom().to_vec(),
                },
            },
            extra: Vec::new(),
        };
        self.m4a.finish(&track, FRAME_LENGTH, last, 0, tags)
    }
}

fn unsupported(what: &'static str) -> Failure {
    failure(Error::Unsupported { at: 0, what })
}
