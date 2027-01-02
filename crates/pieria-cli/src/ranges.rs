//! A host can answer reads from a cache or a remote file without handing the command a path,
//! address or credentials. Each process handles one source of known size and one job.
//!
//! All integers are big-endian. The host writes the size (u64). For each read the command
//! writes R, offset (u64), length (u32) and flushes. The host replies with exactly that many
//! bytes, or closes its pipe on failure. J introduces the final JSON, TS, fMP4 or WebVTT, delimited by EOF.
//! The host limits total traffic and time and accepts the answer only on exit status zero.

mod book;
mod m2ts;
mod segment;
pub(crate) use segment::{ReadWindow, transcode};

use std::cell::{Cell, RefCell};
use std::io::{self, Read, Write};

use pieria_core::{Limits, Source};

use crate::{Failure, failure};

const MAX_READ: usize = 256 * 1024;

use m2ts::Mode;

/// Which answer to return when the host has served the last read.
pub(crate) enum Job {
    Probe,
    Check(pieria_check::Options),
    Book,
    M2ts(Option<(Option<i64>, Option<i64>)>),
    Schedule(Mode),
    InitHevc,
    Window(Option<i64>, Option<i64>, Option<u32>),
    Keyframes(Option<usize>),
    AvcIdrs(usize),
    Subtitles(usize, crate::tracks::Timeline),
    Segment(crate::remux::segment::Request),
}

/// Read one job from the host. Segment jobs also serve decoder threads.
pub(crate) fn run(job: Job) -> Result<(), Failure> {
    let source = || Ranges::new(io::stdin().lock(), io::stdout().lock());
    let limits = Limits::default();
    match job {
        Job::Segment(request) => segment::run(io::stdin(), io::stdout(), request),
        Job::Check(options) => segment::check(&options),
        Job::Subtitles(stream, timeline) => {
            let source = source()?;
            let answer = crate::tracks::read_limited(
                &source,
                Some(stream),
                &limits,
                16 * 1024 * 1024,
                timeline,
            )
            .and_then(|(track, _)| {
                pieria_subs::to_webvtt_limited(&track, 8 * 1024 * 1024)
                    .ok_or(Failure::new(5, "the WebVTT file exceeds 8 MiB"))
            });
            source.send(answer, |out, text| out.write_all(text.as_bytes()))
        }
        Job::Schedule(mode) => {
            let source = source()?;
            source.finish(m2ts::schedule(&source, &limits, mode))
        }
        Job::InitHevc => {
            let source = source()?;
            source.send(
                m2ts::init(&source, &limits).map_err(failure),
                |out, bytes| out.write_all(&bytes),
            )
        }
        Job::Window(a, b, sequence) => {
            let source = source()?;
            source.send(
                m2ts::window(&source, &limits, a, b, sequence).map_err(failure),
                |out, bytes| out.write_all(&bytes),
            )
        }
        Job::M2ts(cut) => {
            let source = source()?;
            let clip = m2ts::Clip::read(&source, &limits);
            match cut {
                None => source.finish(clip.map(|c| c.index)),
                Some((a, b)) => source.send(
                    clip.and_then(|c| c.segment(a, b)).map_err(failure),
                    |out, bytes| out.write_all(&bytes),
                ),
            }
        }
        Job::Book => {
            let source = source()?;
            source.finish(book::inspect(&source, &limits))
        }
        Job::Probe => {
            let source = source()?;
            source.finish(pieria_probe::probe(&source, &limits))
        }
        Job::AvcIdrs(stream) => {
            let source = source()?;
            source.finish(pieria_probe::avc_idrs(&source, &limits, stream))
        }
        Job::Keyframes(stream) => {
            let source = source()?;
            source.finish(pieria_probe::keyframes(&source, &limits, stream))
        }
    }
}

pub(crate) fn m2ts_job(
    command: &std::ffi::OsStr,
    args: &[std::ffi::OsString],
    option: &std::ffi::OsStr,
) -> Result<(), Failure> {
    let invalid = || Failure::new(2, crate::USAGE.trim_end());
    let mode = match option.to_str() {
        Some("--m2ts-avc") => None,
        Some("--m2ts-window") => Some(Mode::Avc),
        Some("--m2ts-hevc-window") => Some(Mode::Hevc),
        _ => return Err(invalid()),
    };
    let boundary = |value: &std::ffi::OsString, sentinel: &str| {
        if value == sentinel {
            Ok(None)
        } else {
            value
                .to_str()
                .and_then(|s| s.parse().ok())
                .map(Some)
                .ok_or_else(invalid)
        }
    };
    match args {
        [video] if command == "keyframes-source" && video == "0" && mode.is_none() => {
            run(Job::M2ts(None))
        }
        [video, audio] if command == "schedule-source" && video == "0" && audio == "1" => {
            run(Job::Schedule(mode.ok_or_else(invalid)?))
        }
        [video, audio]
            if command == "init-source"
                && video == "0"
                && audio == "1"
                && mode == Some(Mode::Hevc) =>
        {
            run(Job::InitHevc)
        }
        [video, audio, start, end, sequence]
            if command == "fragment-source"
                && video == "0"
                && audio == "1"
                && mode == Some(Mode::Hevc) =>
        {
            let seq = sequence
                .to_str()
                .and_then(|s| s.parse().ok())
                .filter(|&n| n > 0)
                .ok_or_else(invalid)?;
            run(Job::Window(
                boundary(start, "first")?,
                boundary(end, "end")?,
                Some(seq),
            ))
        }
        [video, audio, start, end]
            if command == "segment-source" && video == "0" && audio == "1" =>
        {
            let (a, b) = (boundary(start, "first")?, boundary(end, "end")?);
            match mode {
                Some(Mode::Avc) => run(Job::Window(a, b, None)),
                None => run(Job::M2ts(Some((a, b)))),
                _ => Err(invalid()),
            }
        }
        _ => Err(invalid()),
    }
}

fn read_failure() -> Failure {
    Failure::new(3, "can't read the source")
}

fn write_failure() -> Failure {
    Failure::new(1, "can't write to the host")
}

struct Ranges<R, W> {
    size: u64,
    pipes: RefCell<(R, W)>,
    // Even an optional read failure breaks the framing. Never try another request or
    // publish a partial result on a broken pipe.
    broken: Cell<Option<Direction>>,
}

#[derive(Clone, Copy)]
enum Direction {
    Input,
    Output,
}

impl<R: Read, W: Write> Ranges<R, W> {
    fn new(mut input: R, output: W) -> Result<Self, Failure> {
        let mut size = [0; 8];
        input.read_exact(&mut size).map_err(|_| read_failure())?;
        Ok(Self {
            size: u64::from_be_bytes(size),
            pipes: RefCell::new((input, output)),
            broken: Cell::new(None),
        })
    }

    fn finish(
        &self,
        answer: Result<impl serde::Serialize, pieria_core::Error>,
    ) -> Result<(), Failure> {
        self.send(answer.map_err(failure), |out, value| {
            serde_json::to_writer(&mut *out, &value).map_err(io::Error::from)?;
            out.write_all(b"\n")
        })
    }

    fn send<T>(
        &self,
        answer: Result<T, Failure>,
        write: impl FnOnce(&mut W, T) -> io::Result<()>,
    ) -> Result<(), Failure> {
        match self.broken.get() {
            Some(Direction::Input) => return Err(read_failure()),
            Some(Direction::Output) => return Err(write_failure()),
            None => {}
        }
        let value = answer?;
        let mut pipes = self.pipes.try_borrow_mut().map_err(|_| write_failure())?;
        let out = &mut pipes.1;
        out.write_all(b"J")
            .and_then(|()| write(out, value))
            .and_then(|()| out.flush())
            .map_err(|_| write_failure())
    }
}

impl<R: Read, W: Write> Source for Ranges<R, W> {
    fn size(&self) -> Option<u64> {
        Some(self.size)
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        let remaining = usize::try_from(self.size.saturating_sub(offset)).unwrap_or(usize::MAX);
        let count = remaining.min(buf.len()).min(MAX_READ);
        if count == 0 {
            return Ok(0);
        }
        if self.broken.get().is_some() {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        let target = buf.get_mut(..count).ok_or(io::ErrorKind::InvalidInput)?;
        let mut pipes = self.pipes.try_borrow_mut().map_err(io::Error::other)?;
        let (input, output) = &mut *pipes;
        output
            .write_all(b"R")
            .and_then(|()| output.write_all(&offset.to_be_bytes()))
            .and_then(|()| output.write_all(&(count as u32).to_be_bytes()))
            .and_then(|()| output.flush())
            .inspect_err(|_| self.broken.set(Some(Direction::Output)))?;
        input
            .read_exact(target)
            .inspect_err(|_| self.broken.set(Some(Direction::Input)))?;
        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pieria_core::read_exact_at;

    #[test]
    fn reads_only_to_the_announced_end_without_wrapping() {
        let input = [u64::MAX.to_be_bytes().as_slice(), b"abc"].concat();
        let mut log = Vec::new();
        let source = Ranges::new(input.as_slice(), &mut log).unwrap();
        assert_eq!(source.size(), Some(u64::MAX));
        let mut buf = [0; 5];
        assert_eq!(source.read_at(u64::MAX - 3, &mut buf).unwrap(), 3);
        assert_eq!(buf, *b"abc\0\0");
        assert_eq!(source.read_at(u64::MAX, &mut buf).unwrap(), 0);
        assert_eq!(source.read_at(14, &mut []).unwrap(), 0);
        assert_eq!(
            log,
            [
                b"R".as_slice(),
                &(u64::MAX - 3).to_be_bytes(),
                &3u32.to_be_bytes()
            ]
            .concat()
        );
    }

    #[test]
    fn a_large_read_takes_several_bounded_exchanges() {
        let size = MAX_READ + 5;
        let mut input = (size as u64).to_be_bytes().to_vec();
        input.extend(vec![42; size]);
        let mut log = Vec::new();
        let source = Ranges::new(input.as_slice(), &mut log).unwrap();
        let mut buf = vec![0; size];
        read_exact_at(&source, 0, &mut buf).unwrap();
        assert_eq!(buf, vec![42; size]);
        assert_eq!(
            log,
            [
                b"R".as_slice(),
                &0u64.to_be_bytes(),
                &262144u32.to_be_bytes(),
                b"R",
                &262144u64.to_be_bytes(),
                &5u32.to_be_bytes()
            ]
            .concat()
        );
    }

    #[test]
    fn a_short_reply_prevents_further_reads_and_a_result() {
        let input = [20u64.to_be_bytes().as_slice(), b"ab"].concat();
        let mut log = Vec::new();
        let source = Ranges::new(input.as_slice(), &mut log).unwrap();
        let mut buf = [0; 3];
        assert!(source.read_at(4, &mut buf).is_err());
        assert!(source.read_at(5, &mut buf).is_err());
        assert_eq!(source.finish(Ok(123)), Err(read_failure()));
        assert_eq!(log.len(), 13);
    }

    #[test]
    fn output_failures_are_distinct_from_missing_input() {
        let size = 2u64.to_be_bytes();
        let source = Ranges::new(size.as_slice(), &mut [0u8; 0][..]).unwrap();
        assert!(source.read_at(0, &mut [0; 2]).is_err());
        assert_eq!(source.finish(Ok(123)), Err(write_failure()));
        let source = Ranges::new(size.as_slice(), &mut [0u8; 0][..]).unwrap();
        assert_eq!(source.finish(Ok(123)), Err(write_failure()));
    }
}
