//! A copy's chunks as fMP4: the init segment from the source's codec setup, and a fragment per
//! chunk, through `pieria-fmp4`.

use pieria_core::{Error, Limits, Source};
use pieria_fmp4::{AudioCodec, SampleEntry, TrackRun, TrackSetup, VideoCodec, setup};
use pieria_probe::{Codec, Details, Stream};

mod avc;
mod colour;
mod hevc;

pub use avc::AvcFragment;
pub use hevc::HevcFragment;

use crate::time::rescale;
use crate::{Chunk, Clock, File, Frame, Tracks};

/// The track IDs the copy's tracks get.
const VIDEO_ID: u32 = 1;
const AUDIO_ID: u32 = 2;

/// Writes a copy's init segment and fragments.
#[derive(Debug)]
pub struct Fmp4 {
    tracks: Vec<TrackSetup>,
    /// The video's display matrix.
    matrix: [i32; 9],
    /// Each track's clock in the source and in the output: video, then audio.
    clocks: [(Clock, u32); 2],
    /// How far every time moves, in nanoseconds: Melete's copies start their timeline 10 s on.
    offset_ns: i64,
    /// The next fragment's sequence number.
    sequence: u32,
    /// The fragment being written, kept between fragments so its memory is reused.
    out: Vec<u8>,
    /// Where each track's last fragment ended, in the output's ticks: the next one starts
    /// there, as ffmpeg's fragments do.
    ends: [Option<i64>; 2],
    /// Whether each fragment starts at its first frame's own time instead: a transport stream's
    /// frames all have one, so that a copy from a later segment has the full copy's times, and
    /// what comes after a gap stays in its place.
    own_times: bool,
}

/// What the copy's tracks are, from the probe report and the source.
pub struct Streams<'a> {
    /// The video stream's report.
    pub video: &'a Stream,
    /// The audio stream's report.
    pub audio: Option<&'a Stream>,
    /// Whether to keep Dolby Vision's configuration, which makes the track `dvh1`.
    pub dolby_vision: bool,
    /// Whether to copy Dolby Vision profile 7 as profile 8.1: the track gets a profile 8.1
    /// record (and `dvh1`), and every video frame must go through [`crate::To81`] first. Other
    /// profiles are left as they are.
    pub dolby_vision_to_81: bool,
}

impl Fmp4 {
    /// Sets up the copy of `tracks` from `file`, its times moved by `offset_ns`.
    pub fn new<S: Source + ?Sized>(
        source: &S,
        file: &File<'_>,
        tracks: &Tracks,
        streams: &Streams<'_>,
        offset_ns: i64,
        limits: &Limits,
    ) -> Result<Self, Error> {
        let (video_clock, audio_clock) = crate::clocks(file, tracks)?;
        let mut setups = vec![video_setup(source, file, tracks.video, streams, limits)?];
        let mut audio_out = audio_clock.map_or(1, |c| c.timescale);
        if let (Some(id), Some(stream)) = (tracks.audio, streams.audio) {
            let setup = audio_setup(source, file, id, stream, limits)?;
            audio_out = setup.timescale;
            setups.push(setup);
        }
        let video_out = match file {
            // Matroska counts in milliseconds or the like, and AVI in frames: 90 kHz holds both
            // exactly at the usual rates.
            File::Matroska(_) | File::Avi(..) | File::Ts(_) | File::Ps(_) => 90_000,
            File::Mp4(_) => video_clock.timescale,
        };
        if let Some(v) = setups.first_mut() {
            v.timescale = video_out;
        }
        Ok(Self {
            tracks: setups,
            matrix: display_matrix((source, file), streams.video, limits)?,
            clocks: [
                (video_clock, video_out),
                (audio_clock.unwrap_or(video_clock), audio_out),
            ],
            offset_ns,
            sequence: 1,
            out: Vec::new(),
            ends: [None; 2],
            own_times: matches!(file, File::Ts(_)),
        })
    }

    /// Adds the audio track `track` describes beside the video, for frames made anew rather
    /// than copied: their times come in its ticks. `tag` is the source's language.
    pub fn add_audio(&mut self, track: TrackSetup, tag: Option<&str>) -> Result<(), Error> {
        if self.tracks.len() != 1 {
            return Err(unsupported("two audio tracks in a copy"));
        }
        let rate = track.timescale;
        self.tracks.push(TrackSetup {
            id: AUDIO_ID,
            language: tag.and_then(language),
            ..track
        });
        self.clocks[1] = (Clock { timescale: rate }, rate);
        Ok(())
    }

    fn add_host_aac(&mut self, tag: Option<&str>, layout: crate::HostAac) -> Result<(), Error> {
        let rate = 48_000;
        let track = TrackSetup {
            id: AUDIO_ID,
            timescale: rate,
            language: None,
            entry: SampleEntry::Audio {
                sample_rate: rate,
                channels: u16::from(layout.channels()),
                sample_size: 16,
                codec: matroska_audio(&Codec::Aac, &layout.config(), || Ok(Vec::new()))?,
            },
            extra: Vec::new(),
        };
        self.add_audio(track, tag)
    }

    /// The init segment.
    pub fn init(&self) -> Result<Vec<u8>, Error> {
        pieria_fmp4::init_segment_shown(&self.tracks, &[self.matrix])
    }

    /// The fragment for `chunk`.
    pub fn fragment(&mut self, chunk: &Chunk) -> Result<&[u8], Error> {
        let video = self.samples(0, &chunk.video)?;
        let audio = self.samples(1, &chunk.audio)?;
        let mut runs = Vec::with_capacity(2);
        for (id, (base, samples)) in [(VIDEO_ID, &video), (AUDIO_ID, &audio)] {
            if !samples.is_empty() {
                runs.push(TrackRun {
                    track_id: id,
                    base_decode_time: *base,
                    samples,
                });
            }
        }
        self.out = pieria_fmp4::fragment_into(self.sequence, &runs, std::mem::take(&mut self.out))?;
        self.sequence = self.sequence.saturating_add(1);
        Ok(&self.out)
    }

    /// A track's frames as samples in the output's ticks, with the first one's decode time.
    /// Audio is decoded when it's shown: its presentation time may be counted in samples
    /// beside a stored decode time (`Tracks::audio_samples`). A fragment starts where the
    /// track's last one ended, as ffmpeg's do, its first sample lasting up to the second's
    /// time; each sample keeps its own composition offset.
    fn samples<'f>(
        &mut self,
        track: usize,
        frames: &'f [Frame],
    ) -> Result<(u64, Vec<pieria_fmp4::Sample<'f>>), Error> {
        let Some(&(clock, out)) = self.clocks.get(track) else {
            return Ok((0, Vec::new()));
        };
        let offset = rescale(self.offset_ns, 1_000_000_000, out);
        let at = |t: i64| rescale(t, clock.timescale, out).saturating_add(offset);
        let decode = |f: &Frame| if track == 1 { f.pts } else { f.dts };
        let Some(first) = frames.first() else {
            return Ok((0, Vec::new()));
        };
        let base = self
            .ends
            .get(track)
            .copied()
            .flatten()
            .filter(|_| !self.own_times)
            .unwrap_or_else(|| at(decode(first)));
        let mut samples = Vec::with_capacity(frames.len());
        let mut start = base;
        for (i, f) in frames.iter().enumerate() {
            let own = decode(f);
            let end = match frames.get(i + 1) {
                Some(next) => at(decode(next)),
                None if self.own_times => {
                    at(own.saturating_add(i64::try_from(f.duration).unwrap_or(i64::MAX)))
                }
                // Its duration is moved to the output's ticks on its own, as ffmpeg moves it.
                None => at(own).saturating_add(rescale(
                    i64::try_from(f.duration).unwrap_or(i64::MAX),
                    clock.timescale,
                    out,
                )),
            };
            // A duration longer than a sample can hold is cut to the most it can: only a
            // chunk's last frame takes its duration from the file, and its BlockDuration may
            // say anything.
            let duration = end.saturating_sub(start).clamp(0, i64::from(u32::MAX));
            samples.push(pieria_fmp4::Sample {
                data: &f.data,
                duration: u32::try_from(duration).unwrap_or(u32::MAX),
                composition_offset: i32::try_from(at(f.pts).saturating_sub(at(own)))
                    .map_err(|_| out_of_range())?,
                sync: f.keyframe,
            });
            start = start.saturating_add(duration);
        }
        if let Some(e) = self.ends.get_mut(track) {
            *e = Some(start);
        }
        Ok((u64::try_from(base).map_err(|_| out_of_range())?, samples))
    }
}

fn out_of_range() -> Error {
    Error::Unsupported {
        at: 0,
        what: "a time an fMP4 fragment can't hold",
    }
}

fn unsupported(what: &'static str) -> Error {
    Error::Unsupported { at: 0, what }
}

fn video_setup<S: Source + ?Sized>(
    source: &S,
    file: &File<'_>,
    id: u64,
    streams: &Streams<'_>,
    limits: &Limits,
) -> Result<TrackSetup, Error> {
    let Details::Video(v) = &streams.video.details else {
        return Err(unsupported("copying a stream that isn't video as video"));
    };
    let (config, dolby_vision) = match file {
        File::Matroska(mkv) => {
            let track = mkv
                .tracks
                .iter()
                .find(|t| t.number == id)
                .ok_or(unsupported("a track the file doesn't have"))?;
            (
                track.codec_private.clone(),
                crate::dolby_vision::matroska_record(track),
            )
        }
        File::Mp4(movie) => {
            let entry = movie
                .tracks
                .iter()
                .find(|t| u64::from(t.id) == id)
                .and_then(|t| t.entries.first())
                .ok_or(unsupported("a track without a sample description"))?;
            let name = if streams.video.codec == Codec::Hevc {
                b"hvcC"
            } else {
                b"avcC"
            };
            let config = entry.atom(name).map(<[u8]>::to_vec).unwrap_or_default();
            (config, crate::dolby_vision::mp4_record(entry))
        }
        File::Avi(avi, index) if streams.video.codec == Codec::H264 => (
            crate::input::avi::avc_config(source, avi, index, id, limits)?,
            None,
        ),
        File::Avi(avi, index) if streams.video.codec == Codec::Hevc => (
            crate::input::avi::hevc_config(source, avi, index, id, limits)?,
            None,
        ),
        File::Avi(..) => {
            return Err(unsupported(
                "copying video other than H.264 or HEVC from AVI",
            ));
        }
        File::Ts(_) if v.dolby_vision.is_some() && streams.dolby_vision => {
            return Err(unsupported("keeping Dolby Vision from a transport stream"));
        }
        File::Ts(ts) => (
            crate::input::transport::copy::record(source, ts, id, limits)?,
            None,
        ),
        File::Ps(_) => return Err(unsupported("copying video from a program stream")),
    };
    // Profile 7 becomes 8.1 when asked; any other record is kept as it was.
    let converted = dolby_vision
        .as_ref()
        .filter(|_| streams.dolby_vision_to_81)
        .and_then(crate::dolby_vision::record_81);
    let keep = streams.dolby_vision || converted.is_some();
    let dolby_vision = converted.or(dolby_vision).filter(|_| keep);
    if config.is_empty() {
        return Err(unsupported("video without its configuration record"));
    }
    let codec = match streams.video.codec {
        Codec::Hevc => VideoCodec::Hevc {
            config,
            dolby_vision,
        },
        Codec::H264 => VideoCodec::Avc { config },
        _ => return Err(unsupported("copying video other than H.264 or HEVC")),
    };
    let size = |n: u32| u16::try_from(n).map_err(|_| unsupported("a picture too large"));
    Ok(TrackSetup {
        id: VIDEO_ID,
        timescale: 1,
        language: None,
        entry: SampleEntry::Video {
            width: size(v.width)?,
            height: size(v.height)?,
            codec,
        },
        extra: Vec::new(),
    })
}

pub(crate) fn audio_setup<S: Source + ?Sized>(
    source: &S,
    file: &File<'_>,
    id: u64,
    stream: &Stream,
    limits: &Limits,
) -> Result<TrackSetup, Error> {
    let Details::Audio(a) = &stream.details else {
        return Err(unsupported("copying a stream that isn't audio as audio"));
    };
    let sample_rate = a
        .sample_rate
        .ok_or(unsupported("audio of unknown sample rate"))?;
    let channels = a
        .channels
        .and_then(|c| u16::try_from(c).ok())
        .ok_or(unsupported("audio of unknown channels"))?;
    let codec = match file {
        File::Matroska(mkv) => {
            let track = mkv
                .tracks
                .iter()
                .find(|t| t.number == id)
                .ok_or(unsupported("a track the file doesn't have"))?;
            let first = || -> Result<Vec<u8>, Error> {
                pieria_mkv::first_frames(source, mkv, &[id], 1, limits)?
                    .into_iter()
                    .next()
                    .map(|f| f.data)
                    .ok_or(unsupported("audio without frames"))
            };
            matroska_audio(&stream.codec, &track.codec_private, first)?
        }
        File::Mp4(movie) => {
            let entry = movie
                .tracks
                .iter()
                .find(|t| u64::from(t.id) == id)
                .and_then(|t| t.entries.first())
                .ok_or(unsupported("a track without a sample description"))?;
            mp4_audio(&stream.codec, entry)?
        }
        File::Avi(avi, index) => {
            let extra = match &crate::input::avi::stream(avi, id)?.format {
                pieria_avi::Format::Audio(w) => w.extra.as_slice(),
                _ => &[],
            };
            let first = || -> Result<Vec<u8>, Error> {
                let entries = usize::try_from(id).ok().and_then(|i| index.streams.get(i));
                let entry = entries
                    .and_then(|e| e.iter().find(|e| e.size > 0))
                    .ok_or(unsupported("audio without frames"))?;
                pieria_avi::read_chunk(source, entry, limits)
            };
            if stream.codec == Codec::Aac && extra.is_empty() {
                return Err(unsupported("AAC without its AudioSpecificConfig"));
            }
            matroska_audio(&stream.codec, extra, first)?
        }
        File::Ts(ts) => {
            let (first, config) =
                crate::input::transport::copy::audio_setup(source, ts, stream, limits)?;
            matroska_audio(&stream.codec, &config, || Ok(first))?
        }
        File::Ps(_) => return Err(unsupported("copying audio from a program stream")),
    };
    let sample_size = match &codec {
        AudioCodec::Flac { .. } | AudioCodec::Alac { .. } => u16::from(a.bit_depth.unwrap_or(16)),
        _ => 16,
    };
    Ok(TrackSetup {
        id: AUDIO_ID,
        timescale: sample_rate,
        language: stream.language.as_deref().and_then(language),
        entry: SampleEntry::Audio {
            sample_rate,
            channels,
            sample_size,
            codec,
        },
        extra: Vec::new(),
    })
}

/// A three-letter language code as the init segment takes it.
pub(crate) fn language(code: &str) -> Option<[u8; 3]> {
    let bytes: [u8; 3] = code.as_bytes().try_into().ok()?;
    bytes.iter().all(u8::is_ascii_lowercase).then_some(bytes)
}

fn matroska_audio(
    codec: &Codec,
    private: &[u8],
    first: impl FnOnce() -> Result<Vec<u8>, Error>,
) -> Result<AudioCodec, Error> {
    Ok(match codec {
        Codec::Aac => AudioCodec::Mp4a {
            esds: setup::esds(
                u16::try_from(AUDIO_ID).unwrap_or(2),
                setup::object_type::AAC,
                0,
                0,
                Some(private),
            )?,
        },
        Codec::Mp3 => AudioCodec::Mp4a {
            esds: setup::esds(2, setup::object_type::MP3, 0, 0, None)?,
        },
        Codec::Ac3 => AudioCodec::Ac3 {
            dac3: setup::dac3(&first()?)?,
        },
        Codec::Eac3 => AudioCodec::Eac3 {
            dec3: setup::dec3(&first()?)?,
        },
        Codec::Opus => AudioCodec::Opus {
            dops: setup::dops(private)?,
        },
        Codec::Flac => AudioCodec::Flac {
            dfla: setup::dfla(private)?,
        },
        Codec::Alac => AudioCodec::Alac {
            config: setup::alac(private)?,
        },
        _ => return Err(unsupported("copying audio fMP4 can't carry")),
    })
}

fn mp4_audio(codec: &Codec, entry: &pieria_mp4::Entry) -> Result<AudioCodec, Error> {
    let atom = |name: &[u8; 4]| {
        entry
            .atom(name)
            .map(<[u8]>::to_vec)
            .ok_or(unsupported("audio without its configuration box"))
    };
    Ok(match codec {
        Codec::Aac | Codec::Mp3 => AudioCodec::Mp4a {
            esds: atom(b"esds")?,
        },
        Codec::Ac3 => AudioCodec::Ac3 {
            dac3: atom(b"dac3")?,
        },
        Codec::Eac3 => AudioCodec::Eac3 {
            dec3: atom(b"dec3")?,
        },
        Codec::Opus => AudioCodec::Opus {
            dops: atom(b"dOps")?,
        },
        Codec::Flac => AudioCodec::Flac {
            dfla: atom(b"dfLa")?,
        },
        Codec::Alac => AudioCodec::Alac {
            config: atom(b"alac")?,
        },
        _ => return Err(unsupported("copying audio fMP4 can't carry")),
    })
}

/// The matrix to show `video`'s pictures with: an MP4 file's own, as ffmpeg's copies keep it, or
/// one that turns them as the probe says.
fn display_matrix<S: Source + ?Sized>(
    (source, file): (&S, &File<'_>),
    video: &Stream,
    limits: &Limits,
) -> Result<[i32; 9], Error> {
    let (rotation, mirrored) = match &video.details {
        Details::Video(v) => (v.rotation.unwrap_or(0), v.mirrored),
        _ => (0, false),
    };
    let own = match file {
        // Nothing to read again where the probe found it shows them as they're stored.
        File::Mp4(_) if rotation != 0 || mirrored => pieria_mp4::displayed(source, limits)?
            .into_iter()
            .find(|m| u64::from(m.track) == video.id)
            .map(|m| m.values),
        _ => None,
    };
    Ok(own.unwrap_or_else(|| pieria_mp4::turning(f64::from(rotation), mirrored)))
}

#[cfg(test)]
mod tests;
