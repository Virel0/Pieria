//! A video track of a Matroska, MP4, AVI or ASF file, or a transport stream, as the elementary stream a
//! decoder takes, a unit at a time, with each frame's presentation time: what lets a decoder of
//! H.264, HEVC or AV1 byte streams decode the video stored in those files.
//!
//! H.264 and HEVC come as NAL units: the configuration record's (`avcC`, `hvcC`, or Matroska's
//! CodecPrivate holding the same) parameter sets, and any SEI units it holds, first; then each
//! frame's units, split at the lengths before them, parameter sets carried in the frames kept.
//! AV1 comes as temporal units: the configuration record's OBUs (`av1C`) first as a unit of
//! their own, then each frame, which MP4 and Matroska store as one temporal unit without its
//! delimiter, as it is.
//!
//! VC-1 comes from Matroska and ASF as `elementary/vc1.rs` lays it out: the Advanced profile's units
//! after their start codes, the Simple and Main profiles' frames whole after a sequence layer.
//!
//! A transport stream's H.264 and HEVC come after start codes, their parameter sets among them, so
//! none come first. AVI's come as [`crate::each_packet`] gives them, after 4-byte lengths, and
//! the parameter sets the file stores apart come first. ASF's come likewise.
//!
//! MPEG-2 comes a frame of the file's at a time, start codes and all: from Matroska after its
//! CodecPrivate, which holds the sequence header, and from a transport stream as it is.
//!
//! Dolby Vision's base layer is decoded alone, as the plain HEVC (or H.264, or AV1) it is: in
//! HEVC, the units of the two types Dolby uses for its RPUs and enhancement layer (62 and 63,
//! unspecified in H.265's table 7-1) are left out. A track whose base layer isn't meant to be
//! shown without Dolby Vision's processing (profile 5, or any record without a compatible base
//! layer other than profile 7's) is refused.

use std::ops::ControlFlow;

use pieria_core::{Error, Limits, Source};
use pieria_headers::{av1, config, nal};
use pieria_probe::{Codec, Details, Stream};

use crate::File;

/// HEVC NAL unit types Dolby Vision gives its RPUs (62) and enhancement layer (63).
const DOLBY_VISION_UNITS: [u8; 2] = [62, 63];

/// One frame of the track as stored, and when it's shown, in the track's ticks
/// ([`Elementary::tick`]) on its own timeline: Matroska's block timestamp, MP4's presentation
/// time before any edit list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoFrame {
    /// When it's shown.
    pub pts: i64,
    /// Its bytes, as stored.
    pub data: Vec<u8>,
}

/// How a frame is split into the units a decoder takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Split {
    /// NAL units after lengths of this many bytes, less those of the types listed (HEVC's).
    Nal {
        length_size: u8,
        hevc: bool,
        dropped: &'static [u8],
    },
    /// The frame, whole, unless it has no bytes: an AV1 temporal unit, a VP9 frame or
    /// superframe, or an MPEG-2 or MPEG-4 Part 2 frame.
    Av1,
    /// Units after start codes (VC-1's Advanced profile, annex E, and transport streams' H.264
    /// and HEVC), less those of the types listed (HEVC's).
    StartCodes { hevc: bool, dropped: &'static [u8] },
    /// The frame, whole, even of no bytes (VC-1's Simple and Main profiles).
    Whole,
}

/// A video track read as its elementary stream: the units to hand a decoder before the first
/// frame, and each frame's units.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Elementary {
    split: Split,
    config: Vec<Vec<u8>>,
    tick: (u64, u64),
}

fn unsupported(what: &'static str) -> Error {
    Error::Unsupported { at: 0, what }
}

impl Elementary {
    /// The video stream `stream` (of the probe's report of `file`) as its elementary stream.
    /// Refused: video in a codec Pieria doesn't decode, VC-1 other than in Matroska or ASF, a Dolby Vision
    /// track without a base layer to show alone, an H.264 or HEVC track without a configuration record that
    /// reads, an AV1 track whose record doesn't read, an MP4 track with more than one sample
    /// description, and a track of an AVI or ASF file, whose parameter sets [`Elementary::read`] reads.
    /// Units of no bytes in the record are left out.
    pub fn new(file: &File<'_>, stream: &Stream) -> Result<Self, Error> {
        let Details::Video(video) = &stream.details else {
            return Err(unsupported("a stream that isn't video"));
        };
        if matches!(file, File::Avi(..) | File::Asf(_)) {
            return Err(unsupported("decoding an AVI or ASF file's video"));
        }
        if let Some(dv) = &video.dolby_vision
            && (dv.profile == 5 || (dv.compatibility == 0 && dv.profile != 7))
        {
            return Err(unsupported(
                "Dolby Vision without a base layer to show alone, such as profile 5",
            ));
        }
        let id = stream.id;
        if let File::Mp4(movie) = file
            && movie
                .tracks
                .iter()
                .any(|t| u64::from(t.id) == id && t.entries.len() > 1)
        {
            // Samples don't say which description they're coded under.
            return Err(unsupported(
                "an MP4 track with more than one sample description",
            ));
        }
        // Dolby Vision's layers HEVC's base layer is decoded without.
        let dropped: &'static [u8] = match video.dolby_vision {
            Some(_) => &DOLBY_VISION_UNITS,
            None => &[],
        };
        if let File::Ts(_) | File::Ps(_) = file {
            let split = match file {
                File::Ps(_) => in_program(&stream.codec)?,
                _ => in_transport(&stream.codec, dropped)?,
            };
            return Ok(Self {
                split,
                config: Vec::new(),
                tick: tick(file, id)?,
            });
        }
        let (split, mut config) = match stream.codec {
            Codec::H264 => {
                let c = config::parse_avc_config(&crate::ts::config(file, id, b"avcC")?)?;
                let split = Split::Nal {
                    length_size: c.nal_length_size,
                    hevc: false,
                    dropped: &[],
                };
                (split, c.sps.into_iter().chain(c.pps).collect())
            }
            Codec::Hevc => {
                let c = config::parse_hevc_config(&crate::ts::config(file, id, b"hvcC")?)?;
                let units = c
                    .arrays
                    .into_iter()
                    .filter(|a| !dropped.contains(&a.nal_type));
                let split = Split::Nal {
                    length_size: c.nal_length_size,
                    hevc: true,
                    dropped,
                };
                (split, units.flat_map(|a| a.units).collect())
            }
            Codec::Av1 => (Split::Av1, av1_config(file, id)?),
            Codec::Vc1 => vc1::layout(file, id)?,
            // Each frame is a VP8 frame, or a VP9 frame or superframe, handed on whole as AV1's
            // temporal units are; neither has setup data a decoder needs.
            Codec::Vp8 | Codec::Vp9 => (Split::Av1, Vec::new()),
            Codec::Mpeg1Video | Codec::Mpeg2Video => mpeg2(file, id)?,
            Codec::Mpeg4Part2 => mpeg4(file, id)?,
            _ => {
                return Err(unsupported(
                    "decoding video other than H.264, HEVC, AV1, VC-1, VP8, VP9, MPEG-1, MPEG-2 or MPEG-4 Part 2",
                ));
            }
        };
        // A record may list a unit of no bytes, which is no unit.
        config.retain(|u: &Vec<u8>| !u.is_empty());
        Ok(Self {
            split,
            config,
            tick: tick(file, id)?,
        })
    }

    /// [`Elementary::new`] for any file: an AVI file's parameter sets are read from `source`,
    /// its H.264, HEVC or MPEG-4 Part 2 stream's own setup data or its first keyframe. Other video in
    /// AVI is refused. An ASF file's are read likewise, and it may hold VC-1, VP8, VP9, AV1, MPEG-1
    /// and MPEG-2 too.
    pub fn read<S: Source + ?Sized>(
        source: &S,
        file: &File<'_>,
        stream: &Stream,
        limits: &Limits,
    ) -> Result<Self, Error> {
        let headed = matches!(stream.codec, Codec::H264 | Codec::Hevc | Codec::Mpeg4Part2);
        let sets = match file {
            File::Avi(avi, index) if headed => {
                crate::input::avi::parameter_sets(source, avi, index, stream.id, limits)?
            }
            File::Avi(..) => {
                return Err(unsupported(
                    "decoding video other than H.264, HEVC or MPEG-4 Part 2 from AVI",
                ));
            }
            File::Asf(asf) if headed => crate::input::asf::setup(source, asf, stream.id, limits)?,
            File::Asf(_) => return Self::in_asf(file, stream),
            _ => return Self::new(file, stream),
        };
        let hevc = stream.codec == Codec::Hevc;
        if stream.codec == Codec::Mpeg4Part2 {
            return Ok(Self {
                split: Split::Av1,
                config: Some(sets).filter(|s| !s.is_empty()).into_iter().collect(),
                tick: tick(file, stream.id)?,
            });
        }
        // Sets read from the first keyframe come with the start of its first slice, which is its
        // frame's to give.
        let is_set = |unit: &&[u8]| {
            unit.first().is_some_and(|&header| match hevc {
                true => matches!(header >> 1 & 0x3F, 32..=34),
                false => matches!(header & 0x1F, 7 | 8 | 13 | 15),
            })
        };
        let units = nal::annex_b(&sets).into_iter().filter(is_set);
        Ok(Self {
            split: Split::Nal {
                length_size: 4,
                hevc,
                dropped: &[],
            },
            config: units.map(<[u8]>::to_vec).collect(),
            tick: tick(file, stream.id)?,
        })
    }

    /// The video stream `stream` of an ASF file, of a codec whose headers are all in its frames or
    /// its format.
    fn in_asf(file: &File<'_>, stream: &Stream) -> Result<Self, Error> {
        let (split, config) = match stream.codec {
            Codec::Vc1 => vc1::layout(file, stream.id)?,
            Codec::Av1 => (Split::Av1, av1_config(file, stream.id)?),
            Codec::Vp8 | Codec::Vp9 | Codec::Mpeg1Video | Codec::Mpeg2Video => {
                (Split::Av1, Vec::new())
            }
            _ => {
                return Err(unsupported(
                    "decoding video other than H.264, HEVC, MPEG-4 Part 2, MPEG-1, MPEG-2, VC-1, VP8, VP9 or AV1 from ASF",
                ));
            }
        };
        Ok(Self {
            split,
            config,
            tick: tick(file, stream.id)?,
        })
    }

    /// The units to hand the decoder before the first frame's.
    pub fn config(&self) -> &[Vec<u8>] {
        &self.config
    }

    /// The seconds of one of the track's ticks, as a fraction (numerator, denominator).
    pub fn tick(&self) -> (u64, u64) {
        self.tick
    }

    /// Whether the units are HEVC's.
    pub fn is_hevc(&self) -> bool {
        matches!(
            self.split,
            Split::Nal { hevc: true, .. } | Split::StartCodes { hevc: true, .. }
        )
    }

    /// The units of `frame`, as stored, in order. A frame whose lengths run past its end, or
    /// give a unit of no bytes, is refused.
    pub fn units<'a>(&self, frame: &'a [u8]) -> Result<Vec<&'a [u8]>, Error> {
        match self.split {
            Split::Nal {
                length_size,
                dropped,
                ..
            } => Ok(without(nal::length_prefixed(frame, length_size)?, dropped)),
            Split::Av1 if frame.is_empty() => Ok(Vec::new()),
            Split::Av1 | Split::Whole => Ok(vec![frame]),
            Split::StartCodes { dropped, .. } => Ok(without(nal::annex_b(frame), dropped)),
        }
    }
}

/// The OBUs AV1 track `id`'s configuration record holds, which are handed on before the frames.
fn av1_config(file: &File<'_>, id: u64) -> Result<Vec<Vec<u8>>, Error> {
    // Matroska's CodecPrivate, which holds the record, may be left out.
    let obus = match crate::ts::config(file, id, b"av1C") {
        Ok(record) => av1::parse_av1_config(&record)?.config_obus,
        Err(_) => Vec::new(),
    };
    Ok(Some(obus).filter(|o| !o.is_empty()).into_iter().collect())
}

/// How a transport stream's video of `codec` is split, HEVC less the units `dropped`.
fn in_transport(codec: &Codec, dropped: &'static [u8]) -> Result<Split, Error> {
    match codec {
        Codec::H264 => Ok(Split::StartCodes {
            hevc: false,
            dropped: &[],
        }),
        Codec::Hevc => Ok(Split::StartCodes {
            hevc: true,
            dropped,
        }),
        Codec::Mpeg1Video | Codec::Mpeg2Video => Ok(Split::Av1),
        // The Advanced profile's units, its sequence and entry-point headers among them, each
        // after its start code (SMPTE ST 421:2013, annex E).
        Codec::Vc1 => Ok(Split::StartCodes {
            hevc: false,
            dropped: &[],
        }),
        _ => Err(unsupported(
            "decoding video other than H.264, HEVC, MPEG-1, MPEG-2 or VC-1 from a transport stream",
        )),
    }
}

/// How a program stream's frames of `codec` are split.
fn in_program(codec: &Codec) -> Result<Split, Error> {
    match codec {
        Codec::Mpeg1Video | Codec::Mpeg2Video => Ok(Split::Av1),
        _ => Err(unsupported(
            "decoding video other than MPEG-1 or MPEG-2 from a program stream",
        )),
    }
}

/// How MPEG-1 or MPEG-2 track `id` of a Matroska file is split, and its sequence header.
fn mpeg2(file: &File<'_>, id: u64) -> Result<(Split, Vec<Vec<u8>>), Error> {
    let File::Matroska(mkv) = file else {
        return Err(unsupported(
            "decoding MPEG-1 and MPEG-2 other than from Matroska or a transport stream",
        ));
    };
    let track = mkv.tracks.iter().find(|t| t.number == id);
    let header = track.map(|t| t.codec_private.clone());
    Ok((Split::Av1, header.into_iter().collect()))
}

/// How MPEG-4 Part 2 track `id` of a Matroska or MP4 file is split, and the headers before its
/// first picture: Matroska's private data, after the `BITMAPINFOHEADER` of a track made from AVI, or the
/// setup data of MP4's `esds`. A file whose frames hold them needs none here.
fn mpeg4(file: &File<'_>, id: u64) -> Result<(Split, Vec<Vec<u8>>), Error> {
    let stored = crate::ts::config(file, id, b"esds").unwrap_or_default();
    let config = match file {
        File::Matroska(mkv) => {
            let track = mkv.tracks.iter().find(|t| t.number == id);
            track
                .and_then(crate::input::vfw::vfw_mpeg4)
                .unwrap_or(stored)
        }
        File::Mp4(_) if stored.is_empty() => stored,
        File::Mp4(_) => pieria_headers::esds::parse_esds(&stored)?
            .decoder_specific_info
            .unwrap_or_default(),
        File::Avi(..) | File::Asf(_) | File::Ts(_) | File::Ps(_) => {
            return Err(unsupported(
                "decoding MPEG-4 Part 2 from a transport or program stream",
            ));
        }
    };
    Ok((Split::Av1, vec![config]))
}

/// HEVC `units` but those of the types in `dropped`.
fn without<'a>(mut units: Vec<&'a [u8]>, dropped: &[u8]) -> Vec<&'a [u8]> {
    if !dropped.is_empty() {
        units.retain(|u| {
            !u.first()
                .is_some_and(|b| dropped.contains(&((b >> 1) & 0x3F)))
        });
    }
    units
}

/// The seconds of one tick of track `id` of `file`: Matroska's timestamp scale, MP4's media
/// time scale. A scale of 0 is refused.
fn tick(file: &File<'_>, id: u64) -> Result<(u64, u64), Error> {
    let tick = match file {
        File::Matroska(mkv) => (mkv.info.timestamp_scale, 1_000_000_000),
        File::Mp4(movie) => {
            let track = movie.tracks.iter().find(|t| u64::from(t.id) == id);
            (1, track.map_or(0, |t| u64::from(t.timescale)))
        }
        // Shown at multiples of `dwScale` on a clock of `dwRate` ticks.
        File::Avi(avi, _) => (1, u64::from(crate::input::avi::clock(avi, id)?.timescale)),
        File::Asf(_) => (1, u64::from(crate::input::asf::CLOCK.timescale)),
        File::Ts(_) | File::Ps(_) => (1, u64::from(crate::input::transport::CLOCK)),
    };
    if tick.0 == 0 || tick.1 == 0 {
        return Err(Error::Invalid {
            at: 0,
            what: "a track whose time scale is 0",
        });
    }
    Ok(tick)
}

/// Calls `each` with every frame of the video track `id` (Matroska's track number, MP4's track
/// ID) of `file`, in the order they're stored, until the file ends or `each` says to stop.
/// Within `limits`: no frame larger than they allow is read. Matroska frames laced into one
/// block are refused, as they'd share one timestamp.
pub fn each_video_frame<S: Source + ?Sized>(
    source: &S,
    file: &File<'_>,
    id: u64,
    limits: &Limits,
    mut each: impl FnMut(VideoFrame) -> Result<ControlFlow<()>, Error>,
) -> Result<(), Error> {
    match file {
        File::Matroska(mkv) => pieria_mkv::each_frame(source, mkv, &[id], None, limits, |f| {
            if f.lace.count > 1 {
                return Err(unsupported(
                    "video frames laced into one block, which share its timestamp",
                ));
            }
            each(VideoFrame {
                pts: f.timestamp,
                data: f.data,
            })
        }),
        File::Mp4(movie) => {
            let id = u32::try_from(id).map_err(|_| Error::Invalid {
                at: 0,
                what: "a track ID out of range",
            })?;
            pieria_mp4::each_sample(source, movie, &[id], None, limits, |s| {
                each(VideoFrame {
                    pts: s.sample.presentation_time,
                    data: s.data,
                })
            })
        }
        File::Asf(asf) => crate::input::asf::each_video(source, asf, id, limits, |p| {
            each(VideoFrame {
                pts: p.pts,
                data: p.data,
            })
        }),
        File::Avi(..) | File::Ts(_) | File::Ps(_) => Err(unsupported(
            "a video track's frames as stored from other than Matroska, MP4 or ASF",
        )),
    }
}

mod vc1;

#[cfg(test)]
mod tests;
