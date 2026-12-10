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

/// Runs the command on its arguments (those after `subtitles`).
pub(crate) fn run(args: &[OsString]) -> Result<(), Failure> {
    let usage = || Failure::new(2, USAGE.trim_end());
    let mut output = None;
    let mut pictures = None;
    let mut positional = Vec::new();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if arg == "--pictures" {
            pictures = Some(args.next().ok_or_else(usage)?);
        } else if arg == "--to" {
            let format = args.next().and_then(|f| f.to_str()).ok_or_else(usage)?;
            output = Some(match format {
                "webvtt" => Output::WebVtt,
                "ass" => Output::Ass,
                "original" => Output::Original,
                _ => return Err(usage()),
            });
        } else {
            positional.push(arg);
        }
    }
    if let Some(dir) = pictures {
        if output.is_some() {
            return Err(usage());
        }
        let (path, stream) = match positional.as_slice() {
            [path] => (*path, None),
            [path, stream] => (*path, Some(stream_number(stream).ok_or_else(usage)?)),
            _ => return Err(usage()),
        };
        return crate::pictures::run(path, stream, dir);
    }
    let (output, (path, stream)) = match (output, positional.as_slice()) {
        (Some(output), [path]) => (output, (*path, None)),
        (Some(output), [path, stream]) => {
            let stream = stream_number(stream).ok_or_else(usage)?;
            (output, (*path, Some(stream)))
        }
        _ => return Err(usage()),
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

/// A stream's place in the report, as given on the command line.
fn stream_number(arg: &OsString) -> Option<usize> {
    arg.to_str().and_then(|s| s.parse().ok())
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
