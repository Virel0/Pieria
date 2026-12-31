//! `pieria remux FILE OUT --format mkv [--streams N,N,...]`: copies streams of a Matroska or MP4
//! file into a Matroska file, frame for frame, as Melete's make-room compression has ffmpeg copy
//! the streams it doesn't encode (`docs/decisions/matroska-copy.md`).
//!
//! The streams are the ones at the places `--streams` gives in the probe's report, or by
//! default every video, audio and subtitle stream. Chapters, tags and attached files come
//! along. OUT is written under a temporary name of this run's own, OUT with `.{process ID}.{N}.part`
//! added, N the first from 0 that no file has: made only if no file has the name, so a file one
//! run left, even one killed under the same process ID, is never written over, nor stops a later
//! run. It's renamed once whole, so a reader never sees half a file and two copies to one OUT
//! don't write into each other's; a copy that fails removes the temporary file it made, and
//! nothing else. An OUT that exists is replaced, as the other commands replace theirs, unless it's
//! FILE itself, which is refused (status 2). Prints one line of JSON: the streams copied, the
//! chapters and attached files carried, and the output's size in bytes.

use std::ffi::OsString;
use std::fs::OpenOptions;
use std::path::{Path, PathBuf};

use pieria_core::Limits;
use pieria_mkv::WriteError;
use pieria_probe::{Container, Details, Report};
use pieria_remux::{File, to_matroska};
use serde::Serialize;

use super::output::write_failure;
use crate::{Failure, USAGE, failure, open, print_json};

/// What a copy into Matroska was asked to do.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Options {
    pub(crate) file: OsString,
    pub(crate) out: PathBuf,
    /// The streams to copy, by place in the report; None for the default.
    pub(crate) streams: Option<Vec<usize>>,
}

/// What the copy prints.
#[derive(Debug, Serialize)]
struct Summary {
    streams: Vec<usize>,
    chapters: usize,
    attachments: usize,
    bytes: u64,
}

/// Whether `pieria remux`'s arguments ask for Matroska.
pub(crate) fn wanted(args: &[OsString]) -> bool {
    args.windows(2)
        .any(|w| matches!(w, [flag, f] if flag == "--format" && f == "mkv"))
}

/// Reads the arguments after `remux`; None if they don't make sense.
pub(crate) fn options(args: &[OsString]) -> Option<Options> {
    let (file, rest) = args.split_first()?;
    let (out, mut rest) = rest.split_first()?;
    let mut o = Options {
        file: file.clone(),
        out: PathBuf::from(out),
        streams: None,
    };
    let mut format = false;
    while let Some((flag, after)) = rest.split_first() {
        let (value, after) = after.split_first()?;
        let value = value.to_str()?;
        match flag.to_str()? {
            "--format" if value == "mkv" && !format => format = true,
            "--streams" if o.streams.is_none() => {
                let list: Vec<usize> = value
                    .split(',')
                    .map(|s| s.parse().ok())
                    .collect::<Option<_>>()?;
                o.streams = Some(list);
            }
            _ => return None,
        }
        rest = after;
    }
    format.then_some(o)
}

/// Runs the copy.
pub(crate) fn run(args: &[OsString]) -> Result<(), Failure> {
    let o = options(args).ok_or(Failure::new(2, USAGE.trim_end()))?;
    let source = open(&o.file)?;
    if same_file(&source, Path::new(&o.file), &o.out) {
        return Err(Failure::new(2, "OUT is FILE itself"));
    }
    let limits = Limits::default();
    let report = pieria_probe::probe(&source, &limits).map_err(failure)?;
    let streams = match &o.streams {
        Some(list) if list.iter().any(|&s| s >= report.streams.len()) => {
            return Err(Failure::new(
                2,
                "--streams names a stream the file doesn't have",
            ));
        }
        Some(list) => list.clone(),
        None => default_streams(&report),
    };
    let (mkv, movie);
    let file = match report.container {
        Container::Matroska | Container::WebM => {
            mkv = pieria_mkv::read(&source, &limits).map_err(failure)?;
            File::Matroska(&mkv)
        }
        Container::Mp4 | Container::QuickTime => {
            movie = pieria_mp4::read(&source, &limits).map_err(failure)?;
            File::Mp4(&movie)
        }
        _ => {
            return Err(failure(pieria_core::Error::Unsupported {
                at: 0,
                what: "copying into Matroska from other than Matroska or MP4",
            }));
        }
    };
    let (part, out) = new_part(&o.out)?;
    let written = to_matroska(&source, &file, &report, &streams, out, &limits)
        .map_err(write_error)
        .and_then(|out| {
            drop(out);
            crate::locked::rename(&part, &o.out).map_err(|e| write_failure(&e))
        });
    if let Err(f) = written {
        // Nothing more can be done if the temporary file can't be removed either.
        let _ = crate::locked::remove_file(&part);
        return Err(f);
    }
    let bytes = std::fs::metadata(&o.out).map_or(0, |m| m.len());
    print_json(&Summary {
        streams,
        chapters: report.chapters.len(),
        attachments: report.attachments.len(),
        bytes,
    })
}

/// Every video, audio and subtitle stream, as Melete maps them.
fn default_streams(report: &Report) -> Vec<usize> {
    report
        .streams
        .iter()
        .enumerate()
        .filter(|(_, s)| !matches!(s.details, Details::Other))
        .map(|(i, _)| i)
        .collect()
}

/// How many temporary names beside OUT a run tries before giving up.
const PART_NAMES: u32 = 1000;

/// The file this run writes the output into until it's whole, and its name: the first of
/// [`part`]'s names that no file has, made new, so a file already there is never written over or
/// removed.
fn new_part(out: &Path) -> Result<(PathBuf, std::fs::File), Failure> {
    for path in part_names(out) {
        match crate::locked::create_new(&path, OpenOptions::new().write(true)) {
            Ok(file) => return Ok((path, file)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(write_failure(&e)),
        }
    }
    Err(Failure::new(
        1,
        "can't write the output: every temporary name beside it is taken",
    ))
}

/// The temporary names a run writing `out` tries, in order.
pub(crate) fn part_names(out: &Path) -> impl Iterator<Item = PathBuf> {
    (0..PART_NAMES).map(move |n| part(out, n))
}

/// The `n`th temporary name for this run's output: OUT with the process ID and `n` added.
fn part(out: &Path, n: u32) -> PathBuf {
    let mut name = out.as_os_str().to_owned();
    name.push(format!(".{}.{n}.part", std::process::id()));
    PathBuf::from(name)
}

/// Whether `out` names the file `source` is open on, by any path: the same device and inode.
/// An `out` that doesn't exist isn't it.
#[cfg(unix)]
fn same_file(source: &std::fs::File, _: &Path, out: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (source.metadata(), std::fs::metadata(out)) {
        (Ok(a), Ok(b)) => (a.dev(), a.ino()) == (b.dev(), b.ino()),
        _ => false,
    }
}

/// Whether `out` names the file at `path`, both made absolute with links followed: where there
/// are no inodes to compare.
#[cfg(not(unix))]
fn same_file(_: &std::fs::File, path: &Path, out: &Path) -> bool {
    match (std::fs::canonicalize(path), std::fs::canonicalize(out)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

fn write_error(e: WriteError) -> Failure {
    match e {
        WriteError::Input(e) => failure(e),
        WriteError::Output(kind) => Failure::new(1, format!("can't write the output: {kind}")),
    }
}

#[cfg(test)]
mod tests;
