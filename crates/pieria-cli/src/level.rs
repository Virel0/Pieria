//! `pieria level FILE OUT --gain DB --true-peak DBTP [--bitrate KBPS] [--rate HZ]
//! [--threads N]`: a trailer's sound moved by one steady gain and held under a true-peak ceiling,
//! encoded again as AAC, its picture copied as it is, as one MP4 file with its index first: what
//! Melete's second `loudnorm` pass has ffmpeg make (`loudnorm=…:linear=true,aresample=48000`,
//! `-c:v copy -c:a aac -b:a 256k -movflags +faststart -f mp4`), the gain worked out by the host
//! from `pieria loudness`. `docs/decisions/trailer-levelling.md` says how it differs from
//! `loudnorm`.

use std::ffi::OsString;
use std::fs::File;
use std::ops::ControlFlow;

use pieria_aac::encoder::{DELAY, Encoder, Rate, Settings};
use pieria_audio::Audio;
use pieria_compress::limiter::Limiter;
use pieria_core::audio::FloatBlock;
use pieria_core::{Error, Limits, Threads};
use pieria_downmix::Downmix;
use pieria_fmp4::{TrackSetup, WholeTrack};
use pieria_probe::Container;
use pieria_resample::Resampler;

use crate::input::open_audio;
use crate::{Failure, USAGE, failure};

mod layout;
mod video;

/// What the command was asked for.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Options {
    pub(crate) input: OsString,
    pub(crate) output: OsString,
    /// The gain, a factor.
    pub(crate) gain: f64,
    /// The true-peak ceiling, a fraction of full scale.
    pub(crate) ceiling: f64,
    /// The AAC bit rate, bit/s.
    pub(crate) bit_rate: u32,
    /// The sample rate the sound is written at.
    pub(crate) rate: u32,
    pub(crate) threads: Option<Threads>,
}

/// Reads the arguments after `level`; `None` if they don't make sense.
pub(crate) fn options(args: &[OsString]) -> Option<Options> {
    let mut positional = Vec::new();
    let (mut gain, mut peak) = (None, None);
    let mut o = Options {
        input: OsString::new(),
        output: OsString::new(),
        gain: 1.0,
        ceiling: 1.0,
        bit_rate: 256_000,
        rate: 48_000,
        threads: None,
    };
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let mut value = || args.next().and_then(|v| v.to_str());
        let db = |v: &str| {
            v.parse::<f64>()
                .ok()
                .filter(|d| d.is_finite() && d.abs() <= 96.0)
        };
        match arg.to_str() {
            Some("--gain") => gain = Some(db(value()?)?),
            Some("--true-peak") => peak = Some(db(value()?)?).filter(|&p| p <= 0.0),
            Some("--bitrate") => {
                o.bit_rate = value()?
                    .parse::<u32>()
                    .ok()
                    .filter(|&k| k > 0)?
                    .saturating_mul(1000)
            }
            Some("--rate") => {
                o.rate = value()?
                    .parse()
                    .ok()
                    .filter(|r| (8000..=96_000).contains(r))?
            }
            Some("--threads") => {
                o.threads = Some(Threads::new(value()?.parse().ok().filter(|&n| n > 0)?))
            }
            Some(flag) if flag.starts_with("--") => return None,
            _ => positional.push(arg.clone()),
        }
    }
    let [input, output] = positional.as_slice() else {
        return None;
    };
    (o.input, o.output) = (input.clone(), output.clone());
    o.gain = 10f64.powf(gain? / 20.0);
    o.ceiling = 10f64.powf(peak? / 20.0);
    Some(o)
}

/// Runs the command on its arguments (those after `level`).
pub(crate) fn run(args: &[OsString]) -> Result<(), Failure> {
    let o = options(args).ok_or(Failure::new(2, USAGE.trim_end()))?;
    let source = open_audio(&o.input)?;
    let limits = Limits::default();
    let container = pieria_probe::probe(&source, &limits).map(|r| r.container);
    if !matches!(container, Ok(Container::Mp4 | Container::QuickTime)) {
        return Err(Failure::new(
            4,
            "levelling copies video from MP4 and QuickTime files only",
        ));
    }
    let movie = pieria_mp4::read(&source, &limits).map_err(failure)?;
    if movie.fragmented {
        return Err(failure(unsupported("levelling a fragmented movie")));
    }
    let track = video::track(&movie)
        .ok_or_else(|| failure(unsupported("a movie without H.264 or HEVC video")))?;
    let video = video::read(&movie, track, &limits).map_err(failure)?;
    let matrix = pieria_mp4::displayed(&source, &limits)
        .map_err(failure)?
        .into_iter()
        .find(|m| m.track == track.id)
        .map(|m| m.values);
    let mut sound = encode(&source, &o, &limits)?;
    // Sound that starts after the picture starts as late in the copy.
    sound.delay = movie
        .tracks
        .iter()
        .find(|t| &t.handler.bytes() == b"soun")
        .map_or(0, |t| video::leading_empty(t, movie.timescale, o.rate));
    let out = crate::locked::create(&o.output)
        .map_err(|e| Failure::new(1, format!("can't create the output: {}", e.kind())))?;
    write(&source, (&video, matrix), &sound, out)
}

fn unsupported(what: &'static str) -> Error {
    Error::Unsupported { at: 0, what }
}

/// The sound, encoded: the frames one after another, each one's size, the samples per channel
/// the encoder was given, and the track's setup.
pub(crate) struct Sound {
    data: Vec<u8>,
    sizes: Vec<u32>,
    fed: u64,
    setup: TrackSetup,
    /// The source's empty edits before its sound, in the sound's ticks.
    delay: u64,
}

/// Decodes the first audio stream, folds it to channels AAC holds where it must, resamples it
/// to the rate asked for, applies the gain and the limiter, and encodes it.
fn encode<S: pieria_core::Source + Sync>(
    source: &S,
    o: &Options,
    limits: &Limits,
) -> Result<Sound, Failure> {
    let mut job: Option<Job> = None;
    let mut refused = None;
    let threads = o.threads.unwrap_or_else(crate::locked::free_threads);
    let decoded =
        pieria_audio::each_block_threaded(source, None, limits, threads, |audio, speakers| {
            let job = match &mut job {
                Some(job) => job,
                None => match Job::new(o, audio, speakers, limits) {
                    Ok(made) => job.insert(made),
                    Err(why) => {
                        refused = Some(why);
                        return Ok(ControlFlow::Break(()));
                    }
                },
            };
            job.push(audio)?;
            Ok(ControlFlow::Continue(()))
        });
    if let Some(why) = refused {
        return Err(why);
    }
    decoded.map_err(failure)?;
    crate::cut::whole(source, limits)?;
    job.ok_or_else(|| failure(unsupported("a movie without sound")))?
        .finish(o)
        .map_err(failure)
}

/// The sound's processing under way.
struct Job {
    fold: Option<Downmix>,
    order: Vec<usize>,
    resampler: Option<Resampler>,
    limiter: Limiter,
    encoder: Encoder,
    gain: f32,
    shape: (u8, u32),
    all: Vec<f32>,
    folded: Vec<f32>,
    planar: Vec<f32>,
    limited: Vec<f32>,
    data: Vec<u8>,
    sizes: Vec<u32>,
    fed: u64,
}

impl Job {
    fn new(
        o: &Options,
        audio: &Audio<'_>,
        speakers: &[u32],
        limits: &Limits,
    ) -> Result<Self, Failure> {
        let (fold, order) = layout::fold_and_order(speakers)?;
        let channels = order.len() as u8;
        let mut settings = Settings::new(o.rate, channels);
        let least = 8000 * u32::from(channels);
        settings.rate = Rate::Average(o.bit_rate.clamp(least, settings.most_bit_rate()));
        let (source_channels, rate) = shape(audio);
        let threads = o.threads.unwrap_or_else(crate::locked::free_threads);
        let encoder = Encoder::with_threads(settings, limits, threads).map_err(failure)?;
        let resampler = (rate != o.rate)
            .then(|| Resampler::new(rate, o.rate, channels, limits))
            .transpose()
            .map_err(failure)?;
        Ok(Self {
            fold,
            order,
            resampler,
            limiter: Limiter::new(o.rate, channels, o.ceiling as f32),
            encoder,
            gain: o.gain as f32,
            shape: (source_channels, rate),
            all: Vec::new(),
            folded: Vec::new(),
            planar: Vec::new(),
            limited: Vec::new(),
            data: Vec::new(),
            sizes: Vec::new(),
            fed: 0,
        })
    }

    /// Takes one decoded block through to the encoder.
    fn push(&mut self, audio: &Audio<'_>) -> Result<(), Error> {
        if shape(audio) != self.shape {
            return Err(unsupported("audio whose channels or rate change midway"));
        }
        let len = audio.len();
        self.planar(audio);
        let channels = self.order.len() as u8;
        let block = FloatBlock {
            sample_rate: self.shape.1,
            channels,
            len,
            samples: &self.planar,
        };
        let (limiter, encoder, gain) = (&mut self.limiter, &mut self.encoder, self.gain);
        let (limited, data, sizes, fed) = (
            &mut self.limited,
            &mut self.data,
            &mut self.sizes,
            &mut self.fed,
        );
        let mut through = |b: FloatBlock<'_>| -> Result<(), Error> {
            let gained: Vec<f32> = b.samples.iter().map(|&x| x * gain).collect();
            limited.clear();
            limiter.push(&gained, b.len, limited);
            feed(encoder, limited, channels, b.sample_rate, data, sizes, fed)
        };
        match &mut self.resampler {
            Some(r) => r.push(&block, &mut through),
            None => through(block),
        }
    }

    /// Puts `audio`'s channels, folded where they are to be, in the encoder's order.
    fn planar(&mut self, audio: &Audio<'_>) {
        let (channels, rate) = shape(audio);
        let len = audio.len();
        self.all.clear();
        for c in 0..usize::from(channels) {
            match audio {
                Audio::Int(b) => self.all.extend(b.channel_f32(c).into_iter().flatten()),
                Audio::Float(b) => self.all.extend_from_slice(b.channel(c).unwrap_or_default()),
            }
        }
        let source = match &self.fold {
            Some(fold) => {
                let all = FloatBlock {
                    sample_rate: rate,
                    channels,
                    len,
                    samples: &self.all,
                };
                fold.floats(&all, &mut self.folded);
                &self.folded
            }
            None => &self.all,
        };
        self.planar.clear();
        for &c in &self.order {
            let at = c * len;
            self.planar
                .extend_from_slice(source.get(at..at + len).unwrap_or_default());
        }
    }

    /// Flushes the resampler, the limiter and the encoder.
    fn finish(self, o: &Options) -> Result<Sound, Error> {
        let channels = self.order.len() as u8;
        let Self {
            mut resampler,
            mut limiter,
            mut encoder,
            gain,
            mut limited,
            mut data,
            mut sizes,
            mut fed,
            ..
        } = self;
        if let Some(r) = &mut resampler {
            r.finish(&mut |b| {
                let gained: Vec<f32> = b.samples.iter().map(|&x| x * gain).collect();
                limited.clear();
                limiter.push(&gained, b.len, &mut limited);
                feed(
                    &mut encoder,
                    &limited,
                    channels,
                    b.sample_rate,
                    &mut data,
                    &mut sizes,
                    &mut fed,
                )
            })?;
        }
        limited.clear();
        limiter.finish(&mut limited);
        feed(
            &mut encoder,
            &limited,
            channels,
            o.rate,
            &mut data,
            &mut sizes,
            &mut fed,
        )?;
        let settings = *encoder.settings();
        encoder.finish(|frame| {
            sizes.push(frame.len() as u32);
            data.extend_from_slice(frame);
            Ok(())
        })?;
        let setup = layout::audio_setup(&settings, data.len() as u64, fed, o.bit_rate)?;
        Ok(Sound {
            data,
            sizes,
            fed,
            setup,
            delay: 0,
        })
    }
}

/// Encodes `planar` samples of `channels` channels at `rate`, keeping the frames made.
fn feed(
    encoder: &mut Encoder,
    planar: &[f32],
    channels: u8,
    rate: u32,
    data: &mut Vec<u8>,
    sizes: &mut Vec<u32>,
    fed: &mut u64,
) -> Result<(), Error> {
    let len = planar.len() / usize::from(channels.max(1));
    if len == 0 {
        return Ok(());
    }
    *fed += len as u64;
    let block = FloatBlock {
        sample_rate: rate,
        channels,
        len,
        samples: planar,
    };
    encoder.push(&block, |frame| {
        sizes.push(frame.len() as u32);
        data.extend_from_slice(frame);
        Ok(())
    })
}

fn shape(audio: &Audio<'_>) -> (u8, u32) {
    match audio {
        Audio::Int(b) => (b.channels, b.sample_rate),
        Audio::Float(b) => (b.channels, b.sample_rate),
    }
}

/// Writes the file: the file type, the movie box, then the samples in the chunks
/// [`layout::Plan`] lays out, the video's read from the source and shown with its display matrix,
/// if it has one.
fn write<S: pieria_core::Source + ?Sized>(
    source: &S,
    (video, matrix): (&video::Video, Option<[i32; 9]>),
    sound: &Sound,
    out: File,
) -> Result<(), Failure> {
    let video_setup = video
        .setup
        .as_ref()
        .ok_or_else(|| failure(unsupported("no video")))?;
    let durations = layout::audio_durations(sound.sizes.len(), sound.fed);
    let plan = layout::Plan::new(video, &sound.sizes, sound.setup.timescale);
    let none = (Vec::new(), Vec::new());
    let ftyp = pieria_fmp4::file_type(&whole(video_setup, video, sound, &durations, &none));
    let moov = settle(2, ftyp.len() as u64 + layout::MDAT_HEADER, |data_at| {
        let chunks = plan.offsets(data_at);
        let tracks = whole(video_setup, video, sound, &durations, &chunks);
        pieria_fmp4::whole_movie_shown(&tracks, matrix.as_slice()).map_err(failure)
    })?;
    plan.write(source, &ftyp, &moov, &video.offsets, &sound.data, out)
}

/// The movie box `build` makes for samples starting after it, `before` bytes of other boxes
/// before it: built again with the samples moved by its size until that size settles. A box
/// grows only where a track's offsets pass 32 bits and its `stco` becomes a `co64`, once per
/// track, so `tracks` growths, one first build and one that confirms the size suffice.
pub(crate) fn settle(
    tracks: usize,
    before: u64,
    mut build: impl FnMut(u64) -> Result<Vec<u8>, Failure>,
) -> Result<Vec<u8>, Failure> {
    let mut len = 0u64;
    for _ in 0..tracks + 2 {
        let moov = build(before + len)?;
        if moov.len() as u64 == len {
            return Ok(moov);
        }
        len = moov.len() as u64;
    }
    Err(failure(Error::Invalid {
        at: 0,
        what: "a movie box whose size doesn't settle",
    }))
}

/// The two tracks as the whole-file writer takes them, with `chunks` for each.
fn whole<'a>(
    setup: &'a TrackSetup,
    video: &'a video::Video,
    sound: &'a Sound,
    durations: &'a [u32],
    chunks: &'a layout::Chunks,
) -> [WholeTrack<'a>; 2] {
    [
        WholeTrack {
            setup,
            sizes: &video.sizes,
            durations: &video.durations,
            composition: &video.composition,
            sync: &video.sync,
            chunks: &chunks.0,
            media_start: video.skip,
            trim: 0,
            delay: video.delay,
            roll: None,
        },
        WholeTrack {
            setup: &sound.setup,
            sizes: &sound.sizes,
            durations,
            composition: &[],
            sync: &[],
            chunks: &chunks.1,
            media_start: DELAY as u64,
            trim: DELAY as u64,
            delay: sound.delay,
            roll: Some(-1),
        },
    ]
}

#[cfg(test)]
mod tests;
