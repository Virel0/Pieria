//! `pieria pcm FILE [STREAM] --format s16le|f32le [--from SECONDS] [--duration SECONDS]
//! [--channels 1|2] [--rate HZ] [--loudness]`: an audio stream's samples, or a window of them, as
//! raw PCM on standard output, as Melete's fingerprint and analysis pipes read what ffmpeg writes
//! there (`-ss S -t L -i FILE -map 0:a:0 -ac 1 -ar 8000 -f s16le pipe:1`, and `-f f32le` beside
//! `loudnorm`). With `--loudness`, what `pieria loudness` prints for the audio written, at its
//! own channels and rate, follows on standard error as one line of JSON once the audio has
//! ended. `docs/decisions/pcm-command.md` says how.

use std::cell::Cell;
use std::ffi::OsString;
use std::io::{self, BufWriter, StdoutLock, Write};
use std::ops::ControlFlow;

use pieria_audio::Audio;
use pieria_core::audio::{Block, FloatBlock};
use pieria_core::{Error, Limits, Source};
use pieria_downmix::Layout;
use pieria_probe::Codec;

use crate::input::open_audio;
use crate::loudness::Measured;
use crate::{Failure, USAGE, failure};

mod resampling;
mod shape;
#[cfg(test)]
mod tests;
mod window;

use resampling::Resampling;
use shape::{Shape, write_floats};
use window::Window;

/// What the command was asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Options {
    pub(crate) input: OsString,
    pub(crate) stream: Option<usize>,
    /// Where the window starts, after the file's start.
    pub(crate) from_ns: u64,
    /// How long it lasts; `None` to the stream's end.
    pub(crate) duration_ns: Option<u64>,
    /// A fold-down, or `None` to keep the channels.
    pub(crate) channels: Option<Layout>,
    /// The rate to resample to, or `None` to keep the stream's.
    pub(crate) rate: Option<u32>,
    /// `f32le` rather than `s16le`.
    pub(crate) float: bool,
    pub(crate) loudness: bool,
}

/// The highest rate `--rate` takes.
const MOST_RATE: u32 = 768_000;

/// Reads the arguments after `pcm`; `None` if they don't make sense.
pub(crate) fn options(args: &[OsString]) -> Option<Options> {
    let mut o = Options {
        input: OsString::new(),
        stream: None,
        from_ns: 0,
        duration_ns: None,
        channels: None,
        rate: None,
        float: false,
        loudness: false,
    };
    let (mut positional, mut format) = (Vec::new(), None);
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let mut value = || args.next().and_then(|v| v.to_str());
        match arg.to_str() {
            Some("--from") => o.from_ns = window::nanoseconds(value()?)?,
            Some("--duration") => o.duration_ns = Some(window::nanoseconds(value()?)?),
            Some("--channels") => {
                o.channels = Some(match value()? {
                    "1" => Layout::Mono,
                    "2" => Layout::Stereo,
                    _ => return None,
                })
            }
            Some("--rate") => {
                o.rate = Some(
                    value()?
                        .parse()
                        .ok()
                        .filter(|r| (1..=MOST_RATE).contains(r))?,
                )
            }
            Some("--format") => format = Some(value()?),
            Some("--loudness") => o.loudness = true,
            Some(flag) if flag.starts_with("--") => return None,
            _ => positional.push(arg.clone()),
        }
    }
    o.float = match format? {
        "s16le" => false,
        "f32le" => true,
        _ => return None,
    };
    match positional.as_slice() {
        [input] => o.input = input.clone(),
        [input, stream] => {
            o.input = input.clone();
            o.stream = Some(stream.to_str()?.parse().ok()?);
        }
        _ => return None,
    }
    Some(o)
}

/// Where the file starts, which the window counts from: a container may put it after 0; a
/// file that is one stream, as `pieria-audio` tells it, starts at 0, which is known without the
/// probe, which may read the whole file for its length.
fn start_ns<S: Source + ?Sized>(source: &S, limits: &Limits) -> i64 {
    if matches!(pieria_probe::RawFile::sniff(source), Ok(Some(_))) {
        return 0;
    }
    pieria_probe::probe(source, limits)
        .ok()
        .and_then(|r| r.start_ns)
        .unwrap_or(0)
}

/// Runs the command on its arguments (those after `pcm`).
pub(crate) fn run(args: &[OsString]) -> Result<(), Failure> {
    let o = options(args).ok_or(Failure::new(2, USAGE.trim_end()))?;
    let source = open_audio(&o.input)?;
    let limits = Limits::default();
    let start_ns = start_ns(&source, &limits);
    let from_ns = i128::from(start_ns) + i128::from(o.from_ns);
    let read_from = u64::try_from(from_ns).unwrap_or(0);
    let mut job = Job::new(&o, from_ns);
    let mut out = BufWriter::with_capacity(1 << 18, io::stdout().lock());
    let dts = Cell::new(false);
    let measured = if o.loudness {
        pieria_loudness::measure_with(&limits, |found, meter| {
            pieria_audio::each_block_from_ahead(
                &source,
                o.stream,
                &limits,
                read_from,
                |codec| {
                    dts.set(matches!(codec, Codec::Dts));
                    found(codec);
                },
                |audio, speakers, at| {
                    job.dts = dts.get();
                    job.block(audio, speakers, at, &mut out, Some(meter))
                },
            )
            .map(|_| ())
        })
    } else {
        pieria_audio::each_block_from_ahead(
            &source,
            o.stream,
            &limits,
            read_from,
            |codec| dts.set(matches!(codec, Codec::Dts)),
            |audio, speakers, at| {
                job.dts = dts.get();
                job.block(audio, speakers, at, &mut out, None)
            },
        )
        .map(|_| None)
    };
    if let Some(f) = job.failed.take() {
        return Err(f);
    }
    let meter = measured.map_err(failure)?;
    job.finish(&mut out)?;
    out.flush().map_err(write_failure)?;
    if o.loudness {
        let loudness = meter
            .as_ref()
            .map_or(crate::loudness::NOTHING, |m| m.loudness());
        let line = serde_json::to_string(&Measured::from(&loudness))
            .map_err(|_| Failure::new(1, "can't write the measurement"))?;
        let mut err = io::stderr().lock();
        writeln!(err, "{line}").map_err(write_failure)?;
    }
    Ok(())
}

fn write_failure(e: io::Error) -> Failure {
    Failure::new(1, format!("can't write the output: {}", e.kind()))
}

/// The meter's function, given each block of the window.
type Meter<'a, 'b> = &'a mut pieria_loudness::Each<'b>;

/// The stream's samples as the output takes them, once the first block has come.
struct Started {
    rate: u32,
    speakers: Vec<u32>,
    shape: Shape,
    window: Window,
    resampling: Option<Resampling>,
    /// The position of the next sample, counted, once the first sample was taken: later blocks
    /// follow on whatever their containers say, as ffmpeg writes them.
    next: Option<i64>,
}

/// The command as it goes.
struct Job {
    from_ns: i128,
    duration_ns: Option<u64>,
    channels: Option<Layout>,
    rate: Option<u32>,
    float: bool,
    started: Option<Started>,
    /// Whether the window has been written whole, so decoding can stop.
    done: bool,
    failed: Option<Failure>,
    bytes: Vec<u8>,
    planar: Vec<f32>,
    ints: Vec<i32>,
    floats: Vec<f32>,
    /// Whether the stream is DTS, whose surrounds ffmpeg names as the side pair.
    dts: bool,
}

impl Job {
    fn new(o: &Options, from_ns: i128) -> Self {
        Self {
            from_ns,
            duration_ns: o.duration_ns,
            channels: o.channels,
            rate: o.rate,
            float: o.float,
            started: None,
            done: false,
            failed: None,
            bytes: Vec::new(),
            planar: Vec::new(),
            ints: Vec::new(),
            floats: Vec::new(),
            dts: false,
        }
    }

    /// Takes what the window keeps of a decoded block at position `at`, writes what it makes,
    /// and says whether to go on.
    fn block(
        &mut self,
        audio: &Audio<'_>,
        speakers: &[u32],
        at: i64,
        out: &mut BufWriter<StdoutLock<'_>>,
        meter: Option<Meter<'_, '_>>,
    ) -> Result<ControlFlow<()>, Error> {
        if self.done {
            return Ok(ControlFlow::Break(()));
        }
        let rate = rate_of(audio);
        if self.started.is_none() {
            self.started = Some(self.start(rate, speakers)?);
        }
        let Some(started) = self.started.as_mut() else {
            return Ok(ControlFlow::Break(()));
        };
        if started.rate != rate || started.speakers != speakers {
            return Err(Error::Unsupported {
                at: 0,
                what: "a stream whose sample rate or channels change",
            });
        }
        let p = started.next.unwrap_or(at);
        let n = i64::try_from(audio.len()).unwrap_or(i64::MAX);
        let (begin, stop) = started.span();
        if p.saturating_add(n) <= begin {
            return Ok(ControlFlow::Continue(()));
        }
        let (a, b) = (begin.max(p), stop.min(p.saturating_add(n)));
        if b <= a {
            self.done = true;
            return Ok(ControlFlow::Break(()));
        }
        if started.next.is_none()
            && let (Some(r), Ok(gap)) = (started.resampling.as_mut(), u64::try_from(p - begin))
        {
            r.pad(gap, rate)?;
        }
        started.next = Some(p.saturating_add(n));
        let offset = |x: i64| usize::try_from(x - p).unwrap_or(0);
        if let Some(meter) = meter {
            // Only the window itself is measured, not what resampling reads around it.
            let w = started.window;
            let (ma, mb) = (w.start.max(a), w.end.unwrap_or(i64::MAX).min(b));
            if ma < mb {
                let (ints, floats) = (&mut self.ints, &mut self.floats);
                let _ = meter(
                    &slice(ints, floats, audio, offset(ma), offset(mb)),
                    speakers,
                )?;
            }
        }
        let part = slice(
            &mut self.ints,
            &mut self.floats,
            audio,
            offset(a),
            offset(b),
        );
        self.bytes.clear();
        started.write(&part, self.float, &mut self.planar, &mut self.bytes)?;
        if let Err(e) = out.write_all(&self.bytes) {
            self.failed = Some(write_failure(e));
            return Ok(ControlFlow::Break(()));
        }
        if b >= stop {
            self.done = true;
            return Ok(ControlFlow::Break(()));
        }
        Ok(ControlFlow::Continue(()))
    }

    /// The stream's shape and window, from its first block's `rate` and `speakers`.
    fn start(&self, rate: u32, speakers: &[u32]) -> Result<Started, Error> {
        let sixteen = !self.float;
        let shape = Shape::new(speakers, self.channels, sixteen, self.dts)?;
        let window = Window::at(self.from_ns, self.duration_ns, rate);
        let resampling = match self.rate.filter(|&r| r != rate) {
            None => None,
            Some(to) => {
                let lead = window::lead(window.start, rate, to);
                let left = self.duration_ns.map(|d| window::outputs(d, to));
                Some(Resampling::new(rate, to, shape.channels, lead, left)?)
            }
        };
        Ok(Started {
            rate,
            speakers: speakers.to_vec(),
            shape,
            window,
            resampling,
            next: None,
        })
    }

    /// Writes what the resampler still holds.
    fn finish(&mut self, out: &mut BufWriter<StdoutLock<'_>>) -> Result<(), Failure> {
        let Some(started) = self.started.as_mut() else {
            return Ok(());
        };
        let Some(r) = started.resampling.as_mut() else {
            return Ok(());
        };
        self.bytes.clear();
        r.finish(self.float, &mut self.bytes).map_err(failure)?;
        out.write_all(&self.bytes).map_err(write_failure)
    }
}

impl Started {
    /// The positions the job takes input from and up to: the window's, or with resampling the
    /// lead's and as far as the outputs wanted need.
    fn span(&self) -> (i64, i64) {
        match &self.resampling {
            Some(r) => r.span(),
            None => (self.window.start, self.window.end.unwrap_or(i64::MAX)),
        }
    }

    /// Shapes `audio`, a part the window keeps, resamples it if asked, and appends the bytes
    /// it makes to `bytes`.
    fn write(
        &mut self,
        audio: &Audio<'_>,
        float: bool,
        planar: &mut Vec<f32>,
        bytes: &mut Vec<u8>,
    ) -> Result<(), Error> {
        if !float && self.resampling.is_none() && self.shape.sixteen(audio, bytes).is_some() {
            return Ok(());
        }
        self.shape.floats(audio, planar);
        let channels = self.shape.channels;
        let Some(r) = self.resampling.as_mut() else {
            write_floats(planar, channels, !float, bytes);
            return Ok(());
        };
        r.push(planar, audio.len(), self.rate, float, bytes)
    }
}

fn rate_of(audio: &Audio<'_>) -> u32 {
    match audio {
        Audio::Int(b) => b.sample_rate,
        Audio::Float(b) => b.sample_rate,
    }
}

/// Samples `from` to `to` of every channel of `audio`, copied into `ints` or `floats`.
fn slice<'b>(
    ints: &'b mut Vec<i32>,
    floats: &'b mut Vec<f32>,
    audio: &Audio<'_>,
    from: usize,
    to: usize,
) -> Audio<'b> {
    match audio {
        Audio::Int(block) => {
            ints.clear();
            for c in 0..usize::from(block.channels) {
                let samples = block.channel(c).unwrap_or_default();
                ints.extend(samples.get(from..to).unwrap_or_default());
            }
            Audio::Int(Block {
                len: to.saturating_sub(from),
                samples: ints,
                ..*block
            })
        }
        Audio::Float(block) => {
            floats.clear();
            for c in 0..usize::from(block.channels) {
                let samples = block.channel(c).unwrap_or_default();
                floats.extend(samples.get(from..to).unwrap_or_default());
            }
            Audio::Float(FloatBlock {
                len: to.saturating_sub(from),
                samples: floats,
                ..*block
            })
        }
    }
}
