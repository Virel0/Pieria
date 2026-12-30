//! A copy's chunks as MPEG-TS, through `pieria-ts`'s writer: H.264 or HEVC with its audio, each
//! chunk a transport stream of its own that joins the next.

use pieria_core::{Error, Limits, Source};
use pieria_probe::Codec;
use pieria_ts::{Codec as TsCodec, StreamSetup, Writer};

use crate::time::rescale;
use crate::{Chunk, Clock, File, Frame, Streams, Tracks};

/// The 90 kHz clock MPEG-TS counts in.
pub(crate) const CLOCK: u32 = 90_000;

/// The packet IDs ffmpeg gives a program's first two streams: the video and the audio, or an
/// audio stream alone on the first.
pub(crate) const FIRST_PID: u16 = 0x100;
const VIDEO_PID: u16 = FIRST_PID;
pub(crate) const AUDIO_PID: u16 = 0x101;

/// Writes a copy's chunks as MPEG-TS.
#[derive(Debug)]
pub struct Ts {
    writer: Writer,
    /// What the writer was made for.
    setups: Vec<StreamSetup>,
    /// Each track's clock: video, then audio.
    clocks: [Clock; 2],
    /// How far every time moves, in nanoseconds.
    offset_ns: i64,
    /// The chunk being written, kept between chunks so its memory is reused.
    out: Vec<u8>,
}

impl Ts {
    /// Sets up the copy of `tracks` from `file`, its times moved by `offset_ns` (on top of the
    /// 1.4 s the writer adds, as ffmpeg's muxer does).
    pub fn new<S: Source + ?Sized>(
        source: &S,
        file: &File<'_>,
        tracks: &Tracks,
        streams: &Streams<'_>,
        offset_ns: i64,
        limits: &Limits,
    ) -> Result<Self, Error> {
        Self::build(source, file, tracks, streams, offset_ns, limits, None)
    }

    /// Pair a video-only selection with new raw AAC LC stereo frames in the
    /// supplied chunks. Count their times in samples on a 48 kHz clock.
    pub fn stereo_aac<S: Source + ?Sized>(
        source: &S,
        file: &File<'_>,
        tracks: &Tracks,
        streams: &Streams<'_>,
        limits: &Limits,
        audio: &pieria_probe::Stream,
    ) -> Result<Self, Error> {
        Self::host_aac(
            source,
            file,
            tracks,
            streams,
            limits,
            audio,
            crate::HostAac::Stereo,
        )
    }

    /// Pair copied AVC with raw AAC LC frames in the chosen layout.
    /// The caller supplies the audio clock in 48 kHz samples.
    pub fn host_aac<S: Source + ?Sized>(
        source: &S,
        file: &File<'_>,
        tracks: &Tracks,
        streams: &Streams<'_>,
        limits: &Limits,
        audio: &pieria_probe::Stream,
        layout: crate::HostAac,
    ) -> Result<Self, Error> {
        if tracks.audio.is_some() || streams.audio.is_some() || streams.video.codec != Codec::H264 {
            return Err(unsupported("host AAC requires video-only AVC for MPEG-TS"));
        }
        Self::build(
            source,
            file,
            tracks,
            streams,
            0,
            limits,
            Some((audio, layout)),
        )
    }

    fn build<S: Source + ?Sized>(
        source: &S,
        file: &File<'_>,
        tracks: &Tracks,
        streams: &Streams<'_>,
        offset_ns: i64,
        limits: &Limits,
        converted: Option<(&pieria_probe::Stream, crate::HostAac)>,
    ) -> Result<Self, Error> {
        let (video_clock, mut audio_clock) = crate::clocks(file, tracks)?;
        let id = tracks.video;
        let codec = match (&streams.video.codec, file) {
            // As its frames come from `each_transport_packet`.
            (Codec::H264 | Codec::Hevc, File::Ts(_)) if converted.is_none() => TsCodec::AnnexB {
                hevc: streams.video.codec == Codec::Hevc,
            },
            (_, File::Ts(_)) => {
                return Err(unsupported(
                    "copying video other than H.264 or HEVC from a transport stream",
                ));
            }
            (_, File::Ps(_)) => {
                return Err(unsupported("copying video from a program stream"));
            }
            (Codec::H264, File::Avi(avi, index)) => TsCodec::H264 {
                record: crate::input::avi::avc_config(source, avi, index, id, limits)?,
            },
            (Codec::H264, File::Asf(asf)) => TsCodec::H264 {
                record: crate::input::asf::avc_config(source, asf, id, limits)?,
            },
            (Codec::H264, _) => TsCodec::H264 {
                record: config(file, id, b"avcC")?,
            },
            (Codec::Hevc, File::Avi(avi, index)) => TsCodec::Hevc {
                record: crate::input::avi::hevc_config(source, avi, index, id, limits)?,
            },
            (Codec::Hevc, File::Asf(asf)) => TsCodec::Hevc {
                record: crate::input::asf::hevc_config(source, asf, id, limits)?,
            },
            (Codec::Hevc, _) => TsCodec::Hevc {
                record: config(file, id, b"hvcC")?,
            },
            _ => {
                return Err(unsupported(
                    "MPEG-TS copies of video other than H.264 or HEVC",
                ));
            }
        };
        let mut setups = vec![StreamSetup {
            pid: VIDEO_PID,
            codec,
            language: None,
        }];
        if let (Some(id), Some(stream)) = (tracks.audio, streams.audio) {
            setups.push(StreamSetup {
                pid: AUDIO_PID,
                codec: match file {
                    File::Ts(ts) => {
                        crate::input::transport::copy::carried(source, ts, stream, limits)?
                    }
                    _ => audio(file, id, stream)?,
                },
                language: language(file, id, stream),
            });
        }
        if let Some((stream, layout)) = converted {
            if layout == crate::HostAac::Surround71 {
                return Err(unsupported("AAC configuration 12 in ADTS"));
            }
            setups.push(StreamSetup {
                pid: AUDIO_PID,
                codec: TsCodec::Aac {
                    config: layout.config().to_vec(),
                },
                language: language(file, stream.id, stream),
            });
            audio_clock = Some(Clock { timescale: 48_000 });
        }
        Ok(Self {
            writer: Writer::new(&setups)?,
            setups,
            clocks: [video_clock, audio_clock.unwrap_or(video_clock)],
            offset_ns,
            out: Vec::new(),
        })
    }

    /// Adds AAC beside the video, for frames made anew from `file`'s stream `source` rather than
    /// copied: `config` is their AudioSpecificConfig, and their times come in samples of
    /// `sample_rate`. Before the first chunk.
    pub fn add_aac(
        &mut self,
        (file, source): (&File<'_>, &pieria_probe::Stream),
        config: &[u8],
        sample_rate: u32,
    ) -> Result<(), Error> {
        if self.setups.len() != 1 {
            return Err(unsupported("two audio tracks in a copy"));
        }
        self.setups.push(StreamSetup {
            pid: AUDIO_PID,
            codec: TsCodec::Aac {
                config: config.to_vec(),
            },
            language: language(file, source.id, source),
        });
        self.writer = Writer::new(&self.setups)?;
        self.clocks[1] = Clock {
            timescale: sample_rate,
        };
        Ok(())
    }

    /// The transport stream for `chunk`: its frames in decode-time order across the tracks.
    pub fn chunk(&mut self, chunk: &Chunk) -> Result<&[u8], Error> {
        let offset = rescale(self.offset_ns, 1_000_000_000, CLOCK);
        let [video_clock, audio_clock] = self.clocks;
        let at = |t: i64, c: Clock| rescale(t, c.timescale, CLOCK).saturating_add(offset);
        let mut frames: Vec<(usize, i64, i64, &Frame)> = Vec::new();
        for (stream, clock, list) in [
            (0, video_clock, &chunk.video),
            (1, audio_clock, &chunk.audio),
        ] {
            // Audio is decoded when it's shown: its decode time may be the stored one, beside a
            // presentation time counted in samples (`Tracks::audio_samples`).
            frames.extend(list.iter().map(|f| {
                let dts = if stream == 1 { f.pts } else { f.dts };
                (stream, at(f.pts, clock), at(dts, clock), f)
            }));
        }
        // A stable sort keeps each track's own order; a tie puts the video first.
        frames.sort_by_key(|&(stream, _, dts, _)| (dts, stream));
        let size: usize = frames.iter().map(|(.., f)| f.data.len()).sum();
        let out = &mut self.out;
        out.clear();
        out.reserve(size.saturating_add(size / 8).saturating_add(1024));
        self.writer.start_chunk(out);
        for (stream, pts, dts, f) in frames {
            self.writer.write_frame(
                &pieria_ts::Frame {
                    stream,
                    pts,
                    dts,
                    keyframe: f.keyframe,
                    data: &f.data,
                },
                out,
            )?;
        }
        self.writer.end_chunk(out);
        Ok(out)
    }
}

fn unsupported(what: &'static str) -> Error {
    Error::Unsupported { at: 0, what }
}

/// A track's configuration: Matroska's codec private data, or MP4's box `name`.
pub(crate) fn config(file: &File<'_>, id: u64, name: &[u8; 4]) -> Result<Vec<u8>, Error> {
    let found = match file {
        File::Matroska(mkv) => mkv
            .tracks
            .iter()
            .find(|t| t.number == id)
            .map(|t| t.codec_private.clone()),
        File::Mp4(movie) => movie
            .tracks
            .iter()
            .find(|t| u64::from(t.id) == id)
            .and_then(|t| t.entries.first())
            .and_then(|e| e.atom(name))
            .map(<[u8]>::to_vec),
        // A stream's setup data after its format.
        File::Avi(avi, _) => match &crate::input::avi::stream(avi, id)?.format {
            pieria_avi::Format::Audio(w) => Some(w.extra.clone()),
            pieria_avi::Format::Video(b) => Some(b.extra.clone()),
            pieria_avi::Format::Other(_) => None,
        },
        File::Asf(asf) => match &crate::input::asf::stream(asf, id)?.format {
            pieria_asf::Format::Audio(w) => Some(w.extra.clone()),
            pieria_asf::Format::Video(b) => Some(b.extra.clone()),
        },
        // Its streams carry theirs among their frames.
        File::Ts(_) | File::Ps(_) => None,
    };
    found
        .filter(|c| !c.is_empty())
        .ok_or(unsupported("a track without its configuration"))
}

/// How MPEG-TS carries the audio track `id`, whose report is `stream`.
pub(crate) fn audio(
    file: &File<'_>,
    id: u64,
    stream: &pieria_probe::Stream,
) -> Result<TsCodec, Error> {
    if matches!(file, File::Ts(_)) {
        return Err(unsupported("copying audio from a transport stream"));
    }
    if matches!(file, File::Ps(_)) {
        return Err(unsupported("copying audio from a program stream"));
    }
    Ok(match stream.codec {
        Codec::Aac => {
            let config = match file {
                File::Matroska(_) | File::Avi(..) | File::Asf(_) | File::Ts(_) | File::Ps(_) => {
                    config(file, id, b"esds")?
                }
                File::Mp4(_) => pieria_headers::esds::parse_esds(&config(file, id, b"esds")?)?
                    .decoder_specific_info
                    .ok_or(unsupported("AAC without its AudioSpecificConfig"))?,
            };
            TsCodec::Aac { config }
        }
        Codec::AacLatm => TsCodec::AacLatm,
        Codec::Ac3 => TsCodec::Ac3,
        Codec::Eac3 => TsCodec::Eac3,
        Codec::Mp3 => {
            let pieria_probe::Details::Audio(a) = &stream.details else {
                return Err(unsupported("audio without its details"));
            };
            TsCodec::Mp3 {
                sample_rate: a.sample_rate.ok_or(unsupported("MP3 of unknown rate"))?,
            }
        }
        _ => return Err(unsupported("copying audio MPEG-TS can't carry")),
    })
}

/// The language the program map gives: the report's, or `und` where an MP4 track says so, as
/// ffmpeg writes it (`docs/observations/ts-writing.md`); the report leaves `und` out.
pub(crate) fn language(file: &File<'_>, id: u64, stream: &pieria_probe::Stream) -> Option<[u8; 3]> {
    let reported = stream.language.as_deref().and_then(crate::fmp4::language);
    let File::Mp4(movie) = file else {
        return reported;
    };
    let und = movie
        .tracks
        .iter()
        .any(|t| u64::from(t.id) == id && t.language == pieria_mp4::Language::Iso639("und".into()));
    reported.or(und.then_some(*b"und"))
}
