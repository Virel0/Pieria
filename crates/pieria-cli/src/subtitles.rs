//! `pieria subtitles FILE [STREAM] --to webvtt|ass|original`: a text subtitle track as WebVTT,
//! as ASS, or an ASS/SSA track as it is, on standard output. With `--pictures DIR` instead, a
//! picture subtitle stream's pictures, saved in `DIR` (see [`crate::pictures`]).

use std::ffi::OsString;
use std::io::{Read, Write};

use pieria_core::{Error, Limits};
use pieria_subs::{Format, Subtitles};

use crate::{Failure, USAGE, failure, open, write_out};

/// What to write the track as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Output {
    WebVtt,
    Ass,
    /// An ASS or SSA track's own script, for players that draw ASS themselves.
    Original,
}

/// What the arguments ask for.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Options<'a> {
    pub(crate) path: &'a OsString,
    stream: Option<usize>,
    to: To<'a>,
}

/// Where the track goes: to standard output as text, or its pictures into a folder.
#[derive(Debug, PartialEq, Eq)]
enum To<'a> {
    Text(Output),
    Pictures(&'a OsString),
}

impl<'a> Options<'a> {
    /// The folder pictures are saved in, if any are.
    pub(crate) fn folder(&self) -> Option<&'a OsString> {
        match self.to {
            To::Text(_) => None,
            To::Pictures(dir) => Some(dir),
        }
    }
}

/// Reads the arguments after `subtitles`, or `None` where they aren't understood.
pub(crate) fn options(args: &[OsString]) -> Option<Options<'_>> {
    let mut output = None;
    let mut pictures = None;
    let mut positional = Vec::new();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if arg == "--pictures" {
            pictures = Some(args.next()?);
        } else if arg == "--to" {
            output = Some(match args.next()?.to_str()? {
                "webvtt" => Output::WebVtt,
                "ass" => Output::Ass,
                "original" => Output::Original,
                _ => return None,
            });
        } else {
            positional.push(arg);
        }
    }
    let to = match (output, pictures) {
        (Some(output), None) => To::Text(output),
        (None, Some(dir)) => To::Pictures(dir),
        _ => return None,
    };
    let (path, stream) = match positional.as_slice() {
        [path] => (*path, None),
        [path, stream] => (*path, Some(stream.to_str()?.parse().ok()?)),
        _ => return None,
    };
    Some(Options { path, stream, to })
}

/// Runs the command on its arguments (those after `subtitles`).
pub(crate) fn run(args: &[OsString]) -> Result<(), Failure> {
    let Options { path, stream, to } =
        options(args).ok_or_else(|| Failure::new(2, USAGE.trim_end()))?;
    let output = match to {
        To::Text(output) => output,
        To::Pictures(dir) => return crate::pictures::run(path, stream, dir),
    };
    let (subtitles, ass) = read(path, stream)?;
    if output == Output::Original && !ass {
        return Err(Failure::new(
            4,
            "the track isn't ASS or SSA, so has no script of its own",
        ));
    }
    let text = match output {
        Output::WebVtt => pieria_subs::to_webvtt(&subtitles),
        Output::Ass | Output::Original => pieria_subs::to_ass(&subtitles),
    };
    write_out(|out| out.write_all(text.as_bytes()))
}

/// The track, and whether it's ASS or SSA: a subtitle file's only one, or the subtitle stream
/// at `stream` in the report's streams of a Matroska or MP4 file (by default its first).
fn read(path: &OsString, stream: Option<usize>) -> Result<(Subtitles, bool), Failure> {
    let file = open(path)?;
    let limits = Limits::default();
    let mut head = Vec::new();
    (&file).take(4096).read_to_end(&mut head).map_err(|e| {
        failure(Error::Read {
            at: 0,
            kind: e.kind(),
        })
    })?;
    let Some(format) = pieria_subs::format(&head) else {
        return crate::tracks::read(&file, stream, &limits);
    };
    if stream.is_some_and(|s| s != 0) {
        return Err(Failure::new(4, "a subtitle file has only stream 0"));
    }
    let data = read_limited(&file, &limits)?;
    let subtitles = pieria_subs::read_file(&data, &limits).map_err(failure)?;
    Ok((subtitles, format == Format::Ass))
}

/// The whole file, if it fits in one allocation within `limits`.
fn read_limited(file: &std::fs::File, limits: &Limits) -> Result<Vec<u8>, Failure> {
    let size = file
        .metadata()
        .map_err(|e| Failure::new(3, format!("can't read the file: {}", e.kind())))?
        .len();
    limits.allocation(size, 0).map_err(failure)?;
    let mut data = Vec::new();
    let mut file = file;
    std::io::Seek::rewind(&mut file).map_err(|e| {
        failure(Error::Read {
            at: 0,
            kind: e.kind(),
        })
    })?;
    file.take(size).read_to_end(&mut data).map_err(|e| {
        failure(Error::Read {
            at: 0,
            kind: e.kind(),
        })
    })?;
    Ok(data)
}
