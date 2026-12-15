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
use pieria_probe::speakers::{C, CS, L, LFE1, LS, LSR, LSS, R, RS, RSR, RSS};

use super::mixing::{self, Mixing};
use super::samples::from_float;
use super::tags::{Given, vorbis_names};
use crate::input::open_audio;
use crate::{Failure, USAGE, failure};

/// Whether `convert`'s arguments (those after it) ask for FLAC, which this module makes.
pub(crate) fn wanted(args: &[OsString]) -> bool {
    args.windows(2)
        .any(|w| matches!(w, [to, f] if to == "--to" && f == "flac"))
}

/// What the command was asked for.
struct Options {
    input: OsString,
    output: OsString,
    threads: Threads,
    mixing: Option<Mixing>,
    given: Given,
}

fn options(args: &[OsString]) -> Option<Options> {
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
        threads: threads.unwrap_or_else(Threads::free),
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
    let file = File::create(&o.output)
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
                    None => job.insert(Job::start(audio, speakers, &tags, &mut out)?),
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
    /// For each of FLAC's channels in turn, the (folded) channel it takes.
    order: Vec<usize>,
    /// How far each integer moves up (or down, negative), or None for floats.
    shift: Option<i32>,
    /// The stream's shape after folding: channels and rate.
    shape: (u8, u32),
    /// FLAC's bit depth.
    depth: u8,
    /// The block in FLAC's order and bit depth.
    planar: Vec<i32>,
}

impl Job {
    /// The job for a stream whose first block (folded if asked) is `audio`; writes the file's
    /// start, with `tags`.
    fn start(
        audio: &Audio<'_>,
        speakers: &[u32],
        tags: &[(String, String)],
        out: &mut BufWriter<File>,
    ) -> Result<Self, Failure> {
        let (rate, channels, bits, float) = match audio {
            Audio::Int(b) => (b.sample_rate, b.channels, b.bits_per_sample, false),
            Audio::Float(b) => (b.sample_rate, b.channels, 32, true),
        };
        // As ffmpeg's encoder takes samples: up to 16 bits as 16, wider and floats as 24.
        let (depth, shift) = match (float, bits) {
            (true, _) => (24, None),
            (false, 0..=16) => (16, Some(16 - i32::from(bits))),
            (false, _) => (24, Some(24 - i32::from(bits))),
        };
        let order = order(channels, speakers)?;
        let settings = Settings::new(rate, channels, depth);
        let encoder = Encoder::new(settings, &Limits::default()).map_err(failure)?;
        let names: Vec<(&str, &str)> = tags.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let header = file_header(&encoder.stream_info(), &names, 0).map_err(failure)?;
        out.write_all(&header).map_err(write_failure)?;
        Ok(Self {
            encoder,
            order,
            shift,
            shape: (channels, rate),
            depth,
            planar: Vec::new(),
        })
    }

    /// Converts and encodes one decoded (and folded) block, writing the frames it completes.
    fn push(&mut self, audio: &Audio<'_>, out: &mut BufWriter<File>) -> Result<(), Failure> {
        let (channels, rate, len) = match audio {
            Audio::Int(b) => (b.channels, b.sample_rate, b.len),
            Audio::Float(b) => (b.channels, b.sample_rate, b.len),
        };
        if (channels, rate) != self.shape {
            return Err(failure(Error::Unsupported {
                at: 0,
                what: "audio whose channels or rate change midway",
            }));
        }
        self.planar.clear();
        for &from in &self.order {
            match (audio, self.shift) {
                (Audio::Int(b), Some(shift)) => {
                    let channel = b.channel(from).unwrap_or_default();
                    let moved = channel.iter().map(|&s| match shift {
                        0.. => s << shift,
                        _ => s >> -shift,
                    });
                    self.planar.extend(moved);
                }
                (Audio::Float(b), None) => {
                    let channel = b.channel(from).unwrap_or_default();
                    self.planar.extend(channel.iter().map(|&x| from_float(x)));
                }
                _ => {}
            }
        }
        let block = Block {
            sample_rate: rate,
            bits_per_sample: self.depth,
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

/// For each of FLAC's channels, the decoded channel it takes: FLAC's order for the count
/// (RFC 9639, 9.1.3), its surround pair taking the source's one pair at the side or the back,
/// as ALAC's does. Channels whose speakers aren't known go in order, as the layout FLAC assumes
/// for their count. Others are refused, so the host can run ffmpeg, which marks the layout.
fn order(channels: u8, speakers: &[u32]) -> Result<Vec<usize>, Failure> {
    let refuse = |what| failure(Error::Unsupported { at: 0, what });
    if channels <= 2 || speakers.iter().all(|&s| s == 0) {
        return Ok((0..usize::from(channels)).collect());
    }
    let wanted: &[u32] = match channels {
        3 => &[L, R, C],
        4 => &[L, R, LS, RS],
        5 => &[L, R, C, LS, RS],
        6 => &[L, R, C, LFE1, LS, RS],
        7 => &[L, R, C, LFE1, CS, LSS, RSS],
        8 => &[L, R, C, LFE1, LSR, RSR, LSS, RSS],
        _ => return Err(refuse("FLAC with more than 8 channels")),
    };
    let surrounds = channels <= 6;
    wanted
        .iter()
        .map(|&w| {
            let takes: &[u32] = match w {
                LS if surrounds => &[LS, LSS, LSR],
                RS if surrounds => &[RS, RSS, RSR],
                _ => &[w],
            };
            speakers.iter().position(|s| takes.contains(s))
        })
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| refuse("channels other than the speakers FLAC assumes for their count"))
}
