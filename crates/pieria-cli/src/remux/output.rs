//! The segment files of `pieria remux` and the list of finished ones.

use std::ffi::OsStr;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use pieria_core::Error;
use pieria_remux::Chunk;

use crate::{Failure, failure};

/// The segment files and the list of finished ones.
pub(crate) struct Output<'a> {
    dir: &'a Path,
    first: usize,
    /// Each segment's start, in seconds.
    starts: Vec<f64>,
    /// The segment being written, its file, and where its video ends so far, in seconds.
    current: Option<(usize, std::fs::File, f64)>,
    /// The finished segments, from `first` on, with their lengths in seconds.
    lengths: Vec<(usize, f64)>,
    /// The video's ticks per second.
    scale: u32,
    /// Whether the segments are fMP4, rather than MPEG-TS.
    fmp4: bool,
}

impl<'a> Output<'a> {
    pub(crate) fn new(
        dir: &'a Path,
        first: usize,
        starts_ns: &[i64],
        scale: u32,
        fmp4: bool,
    ) -> Self {
        Self {
            dir,
            first,
            starts: starts_ns.iter().map(|&ns| seconds(ns)).collect(),
            current: None,
            lengths: Vec::new(),
            scale,
            fmp4,
        }
    }

    pub(crate) fn add(&mut self, chunk: &Chunk, bytes: &[u8]) -> Result<(), Failure> {
        self.append(chunk.segment, bytes)?;
        if let Some((_, _, end)) = self.current.as_mut() {
            *end = end.max(video_end(chunk, self.scale));
        }
        Ok(())
    }

    /// Writes `bytes` on to segment `n`'s file, finishing the segment before when it's another.
    pub(crate) fn append(&mut self, n: usize, bytes: &[u8]) -> Result<(), Failure> {
        if self.current.as_ref().is_some_and(|(open, ..)| *open != n) {
            self.close(None)?;
        }
        if self.current.is_none() {
            let file = std::fs::File::create(self.part(n)).map_err(|e| write_failure(&e))?;
            self.current = Some((n, file, f64::NEG_INFINITY));
        }
        if let Some((_, file, _)) = self.current.as_mut() {
            file.write_all(bytes).map_err(|e| write_failure(&e))?;
        }
        Ok(())
    }

    /// Writes segment `n`'s last bytes and finishes it, `length` seconds long: an audio-only
    /// copy's, whose length comes from its frames rather than the start times.
    pub(crate) fn end(&mut self, n: usize, bytes: &[u8], length: f64) -> Result<(), Failure> {
        self.append(n, bytes)?;
        self.close(Some(length))
    }

    /// [`end`](Self::end) for the last segment, listed by the [`finish`](Self::finish) that
    /// follows at once. A list put in place of one written a moment before waits for that one
    /// to reach the disk: 10 ms on ext4.
    pub(crate) fn end_last(&mut self, n: usize, bytes: &[u8], length: f64) -> Result<(), Failure> {
        self.append(n, bytes)?;
        self.place(Some(length))
    }

    /// Finishes the segment being written: renames it into place and lists it, `length`
    /// seconds long, or by default from its start to the next one's.
    fn close(&mut self, length: Option<f64>) -> Result<(), Failure> {
        if self.current.is_none() {
            return Ok(());
        }
        self.place(length)?;
        self.write_list(false)
    }

    /// [`close`](Self::close) without writing the list.
    fn place(&mut self, length: Option<f64>) -> Result<(), Failure> {
        let Some((n, file, end)) = self.current.take() else {
            return Ok(());
        };
        drop(file);
        std::fs::rename(self.part(n), self.dir.join(self.name(n)))
            .map_err(|e| write_failure(&e))?;
        let start = self.starts.get(n).copied().unwrap_or(0.0);
        let length =
            length.unwrap_or_else(|| self.starts.get(n + 1).copied().unwrap_or(end) - start);
        self.lengths.push((n, length.max(0.0)));
        Ok(())
    }

    /// Segment `n`'s file name.
    fn name(&self, n: usize) -> String {
        format!("seg{n}.{}", if self.fmp4 { "m4s" } else { "ts" })
    }

    /// Where segment `n` is written before it's complete.
    fn part(&self, n: usize) -> PathBuf {
        self.dir.join(format!("{}.part", self.name(n)))
    }

    pub(crate) fn finish(mut self) -> Result<(), Failure> {
        self.place(None)?;
        self.write_list(true)
    }

    /// [`finish`](Self::finish) where the file ends early, at byte `at`: the last segment is as
    /// long as its video. Refused where the file holds nothing of the segments asked for.
    pub(crate) fn finish_cut(mut self, at: u64) -> Result<(), Failure> {
        if self.current.is_none() && self.lengths.is_empty() {
            return Err(failure(Error::Truncated { at }));
        }
        let length = self
            .current
            .as_ref()
            .map(|&(n, _, end)| end - self.starts.get(n).copied().unwrap_or(0.0));
        self.place(length)?;
        self.write_list(true)
    }

    fn write_list(&self, ended: bool) -> Result<(), Failure> {
        let target = self
            .lengths
            .iter()
            .map(|&(_, l)| l)
            .fold(0.0f64, f64::max)
            .ceil();
        let (version, map) = if self.fmp4 {
            (7, "#EXT-X-MAP:URI=\"init.mp4\"\n")
        } else {
            (3, "")
        };
        let mut list = String::new();
        let _ = write!(
            list,
            "#EXTM3U\n#EXT-X-VERSION:{version}\n#EXT-X-TARGETDURATION:{target}\n#EXT-X-MEDIA-SEQUENCE:{}\n{map}",
            self.first
        );
        for &(n, length) in &self.lengths {
            let _ = write!(list, "#EXTINF:{length:.6},\n{}\n", self.name(n));
        }
        if ended {
            list.push_str("#EXT-X-ENDLIST\n");
        }
        write_atomically(&self.dir.join("segments.m3u8"), list.as_bytes())
    }
}

/// Where a chunk's video ends, in seconds on the file's timeline: its latest frame's
/// presentation time plus its duration.
fn video_end(chunk: &Chunk, scale: u32) -> f64 {
    chunk
        .video
        .iter()
        .map(|f| {
            let end = f
                .pts
                .saturating_add(i64::try_from(f.duration).unwrap_or(i64::MAX));
            seconds(rescale_ns_back(end, scale))
        })
        .fold(f64::NEG_INFINITY, f64::max)
}

/// Ticks of a clock in nanoseconds.
pub(crate) fn rescale_ns_back(ticks: i64, timescale: u32) -> i64 {
    let ns = i128::from(ticks) * 1_000_000_000 / i128::from(timescale.max(1));
    i64::try_from(ns).unwrap_or(0)
}

pub(crate) fn seconds(ns: i64) -> f64 {
    // Lossy only past 2^53 ns, about 104 days.
    #[allow(
        clippy::cast_precision_loss,
        reason = "times well within f64's exact range"
    )]
    let s = ns as f64 / 1e9;
    s
}

/// Writes `bytes` to `path` through a temporary file renamed into place, so a reader never sees
/// it half written.
pub(crate) fn write_atomically(path: &Path, bytes: &[u8]) -> Result<(), Failure> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(OsStr::new(".part"));
    std::fs::write(&tmp, bytes).map_err(|e| write_failure(&e))?;
    std::fs::rename(&tmp, path).map_err(|e| write_failure(&e))
}

pub(crate) fn write_failure(e: &std::io::Error) -> Failure {
    Failure::new(1, format!("can't write the output: {}", e.kind()))
}
