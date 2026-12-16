//! Sample descriptions: how a track's samples are coded. A video entry's fixed fields follow
//! 3GPP TS 26.244 (table 6.2), an audio entry's ETSI TS 102 366 (annex F.3). Each codec's
//! configuration goes in as the body of the box MP4 keeps it in, as `pieria-mp4` reads it from a
//! file; where a container hands over something else, the `pieria-headers` readers and this
//! crate's callers turn it into that body first.

use pieria_core::Error;

use crate::boxes::Writer;

/// How a track's samples are coded, with the fixed fields its sample description needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SampleEntry {
    /// A video track's.
    Video {
        /// Width in pixels.
        width: u16,
        /// Height in pixels.
        height: u16,
        /// The codec and its configuration.
        codec: VideoCodec,
    },
    /// An audio track's.
    Audio {
        /// Samples per second, which is also the track's time scale in every file observed.
        sample_rate: u32,
        /// Channels.
        channels: u16,
        /// Bits per sample: 16 for lossy codecs, as ffmpeg writes; the source's for FLAC and
        /// ALAC.
        sample_size: u16,
        /// The codec and its configuration.
        codec: AudioCodec,
    },
}

/// A video codec, with its configuration as the body of MP4's box for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VideoCodec {
    /// HEVC: `hvc1` with its `hvcC` record, or `dvh1` when Dolby Vision's record comes too.
    Hevc {
        /// The `hvcC` body.
        config: Vec<u8>,
        /// Dolby Vision's configuration, which makes the entry `dvh1`.
        dolby_vision: Option<DolbyVision>,
    },
    /// H.264: `avc1` with its `avcC` record.
    Avc {
        /// The `avcC` body.
        config: Vec<u8>,
    },
    /// AV1: `av01` with its `av1C` record (AV1 Codec ISO Media File Format Binding, 2.2 and
    /// 2.3), the samples being temporal units without their temporal delimiters.
    Av1 {
        /// The `av1C` body.
        config: Vec<u8>,
    },
}

/// Dolby Vision's configuration record, in the box a source file or Matroska mapping kept it in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DolbyVision {
    /// The box: `dvcC`, `dvvC` or `dvwC`, as the source gave it (Matroska's `BlockAddIDType`
    /// names the same boxes).
    pub kind: [u8; 4],
    /// The record.
    pub record: Vec<u8>,
}

/// An audio codec, with its configuration as the body of MP4's box for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AudioCodec {
    /// `mp4a` with an `esds` box: AAC (object type 0x40), or MP3 (0x6B).
    Mp4a {
        /// The `esds` body.
        esds: Vec<u8>,
    },
    /// AC-3: `ac-3` with a `dac3` box (ETSI TS 102 366, F.4).
    Ac3 {
        /// The `dac3` body.
        dac3: Vec<u8>,
    },
    /// E-AC-3: `ec-3` with a `dec3` box (ETSI TS 102 366, F.6).
    Eac3 {
        /// The `dec3` body.
        dec3: Vec<u8>,
    },
    /// FLAC: `fLaC` with a `dfLa` box (Encapsulation of FLAC in ISO Base Media File Format).
    Flac {
        /// The `dfLa` body: version and flags, then metadata blocks.
        dfla: Vec<u8>,
    },
    /// Apple Lossless: `alac` with an `alac` box.
    Alac {
        /// The inner `alac` box's body: version and flags, then the magic cookie.
        config: Vec<u8>,
    },
    /// Opus: `Opus` with a `dOps` box (Encapsulation of Opus in ISO Base Media File Format).
    Opus {
        /// The `dOps` body.
        dops: Vec<u8>,
    },
}

/// A box to put in a sample description after the codec's configuration, such as `colr`,
/// `pasp` or `btrt`, written as given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtraBox {
    /// Its type.
    pub kind: [u8; 4],
    /// Its body, without the header.
    pub body: Vec<u8>,
}

impl SampleEntry {
    /// Whether the track is AV1, for which the file type must name the `av01` brand (AV1 Codec
    /// ISO Media File Format Binding, 2.1).
    pub(crate) fn av1(&self) -> bool {
        matches!(
            self,
            Self::Video {
                codec: VideoCodec::Av1 { .. },
                ..
            }
        )
    }

    /// Whether the track is coded by one of Dolby's codecs (AC-3, E-AC-3, Dolby Vision), for
    /// which ffmpeg adds Dolby's brand to the file type.
    pub(crate) fn dolby(&self) -> bool {
        matches!(
            self,
            Self::Video {
                codec: VideoCodec::Hevc {
                    dolby_vision: Some(_),
                    ..
                },
                ..
            } | Self::Audio {
                codec: AudioCodec::Ac3 { .. } | AudioCodec::Eac3 { .. },
                ..
            }
        )
    }

    /// Checks what the description can't be written without.
    pub(crate) fn check(&self) -> Result<(), Error> {
        match self {
            Self::Video {
                codec:
                    VideoCodec::Hevc {
                        dolby_vision: Some(dv),
                        ..
                    },
                ..
            } if !matches!(&dv.kind, b"dvcC" | b"dvvC" | b"dvwC") => Err(Error::Invalid {
                at: 0,
                what: "a Dolby Vision box other than dvcC, dvvC and dvwC",
            }),
            Self::Audio { sample_rate: 0, .. } => Err(Error::Invalid {
                at: 0,
                what: "an audio track with a sample rate of zero",
            }),
            _ => Ok(()),
        }
    }

    /// Writes the sample description, then `extra` inside it.
    pub(crate) fn write(&self, w: &mut Writer, extra: &[ExtraBox]) -> Result<(), Error> {
        match self {
            Self::Video {
                width,
                height,
                codec,
            } => video(w, *width, *height, codec, extra),
            Self::Audio {
                sample_rate,
                channels,
                sample_size,
                codec,
            } => {
                let fields = AudioFields {
                    sample_rate: *sample_rate,
                    channels: *channels,
                    sample_size: *sample_size,
                };
                audio(w, &fields, codec, extra)
            }
        }
    }
}

/// The fields every sample description starts with: six reserved bytes, then the data
/// reference, the only one there is.
fn common(w: &mut Writer) {
    w.zeros(6);
    w.u16(1);
}

fn video(
    w: &mut Writer,
    width: u16,
    height: u16,
    codec: &VideoCodec,
    extra: &[ExtraBox],
) -> Result<(), Error> {
    let (kind, config_kind, config, dolby_vision) = match codec {
        VideoCodec::Hevc {
            config,
            dolby_vision: None,
        } => (b"hvc1", b"hvcC", config, None),
        VideoCodec::Hevc {
            config,
            dolby_vision: Some(dv),
        } => (b"dvh1", b"hvcC", config, Some(dv)),
        VideoCodec::Avc { config } => (b"avc1", b"avcC", config, None),
        VideoCodec::Av1 { config } => (b"av01", b"av1C", config, None),
    };
    w.boxed(kind, |w| {
        common(w);
        w.zeros(16); // pre-defined and reserved
        w.u16(width);
        w.u16(height);
        w.u32(0x0048_0000); // 72 dpi across
        w.u32(0x0048_0000); // and down
        w.zeros(4); // reserved
        w.u16(1); // one frame per sample
        w.zeros(32); // the compressor's name, a counted string, here empty
        w.u16(0x0018); // colour with no alpha
        w.u16(0xFFFF); // pre-defined, -1
        w.raw(config_kind, config)?;
        if let Some(dv) = dolby_vision {
            w.raw(&dv.kind, &dv.record)?;
        }
        extras(w, extra)
    })
}

/// An audio entry's own fields.
struct AudioFields {
    sample_rate: u32,
    channels: u16,
    sample_size: u16,
}

fn audio(
    w: &mut Writer,
    fields: &AudioFields,
    codec: &AudioCodec,
    extra: &[ExtraBox],
) -> Result<(), Error> {
    let (kind, config_kind, config) = match codec {
        AudioCodec::Mp4a { esds } => (b"mp4a", b"esds", esds),
        AudioCodec::Ac3 { dac3 } => (b"ac-3", b"dac3", dac3),
        AudioCodec::Eac3 { dec3 } => (b"ec-3", b"dec3", dec3),
        AudioCodec::Flac { dfla } => (b"fLaC", b"dfLa", dfla),
        AudioCodec::Alac { config } => (b"alac", b"alac", config),
        AudioCodec::Opus { dops } => (b"Opus", b"dOps", dops),
    };
    w.boxed(kind, |w| {
        common(w);
        w.zeros(8); // reserved
        w.u16(fields.channels);
        w.u16(fields.sample_size);
        w.zeros(4); // pre-defined and reserved
        w.u32(u32::from(entry_rate(fields.sample_rate)) << 16);
        w.raw(config_kind, config)?;
        extras(w, extra)
    })
}

/// The rate an audio entry's 16.16 field can hold: the sample rate, halved until it fits, as
/// ffmpeg writes it (`docs/observations/fmp4-writing.md`). The media header's time scale keeps
/// the real rate.
fn entry_rate(sample_rate: u32) -> u16 {
    let mut rate = sample_rate;
    while rate > u32::from(u16::MAX) {
        rate /= 2;
    }
    u16::try_from(rate).unwrap_or(u16::MAX)
}

fn extras(w: &mut Writer, extra: &[ExtraBox]) -> Result<(), Error> {
    for b in extra {
        w.raw(&b.kind, &b.body)?;
    }
    Ok(())
}
