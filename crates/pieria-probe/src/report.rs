//! The description of a file: Pieria's own types, versioned by [`SCHEMA`].

use std::collections::BTreeMap;

use crate::Codec;

/// The version of these types. It goes up when a field changes meaning or goes away; new fields
/// don't change it.
pub const SCHEMA: u32 = 1;

/// What a file holds.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Report {
    /// [`SCHEMA`], the version of these types.
    pub schema: u32,
    /// The container.
    pub container: Container,
    /// Presentation timing for a DTS stream in a DTS-HD file wrapper.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub dts_hd_header: Option<DtsHdHeader>,
    /// How long the file plays, in nanoseconds, if it says.
    pub duration_ns: Option<u64>,
    /// When the file starts, in nanoseconds on its own timeline, as ffprobe's `start_time`: a
    /// transport or program stream's earliest presentation time, Matroska's earliest first audio
    /// or video frame, ASF's likewise but for video whose times only say when it's decoded, or
    /// the earliest audio or video track's start after its MP4 edit list. It
    /// may be far from zero in a transport stream, and below zero where an edit list says so or
    /// a program stream starts in its clock's last minute.
    pub start_ns: Option<i64>,
    /// The file's size over its duration, in bits per second.
    pub bit_rate: Option<u64>,
    /// The streams, in the order the file lists them.
    pub streams: Vec<Stream>,
    /// The chapters: Matroska's default edition's (or the first's), an MP4 file's chapter list
    /// or Nero's, an ASF file's, or those of an MP3, FLAC or Ogg file's tags, in the file's order.
    pub chapters: Vec<Chapter>,
    /// The attached files, such as fonts, and pictures, such as cover art, without their bytes.
    pub attachments: Vec<Attachment>,
    /// The file's tags, as ffprobe's format tags, each name in lower case so that a host finds
    /// it whatever letter case the file spells it in: `title`, `artist`, `album`,
    /// `album_artist`, `composer`, `narrator`, `genre`, `date`, `track` and the others
    /// [`crate::tags::read`] names, for the files it reads; for Matroska and WebM, the
    /// segment's title and the tags about the whole file, named as ffmpeg names them (a tag in
    /// a language as `name-fre`, one nested in another as `parent/name`). Where two names
    /// differ only in letter case, the later one's value is kept. An Ogg file's are its first
    /// stream's comments, which ffprobe lists under that stream. An AVI file's are the texts of its
    /// `INFO` list. Other files give none.
    #[cfg_attr(feature = "serde", serde(default))]
    pub tags: BTreeMap<String, String>,
}

/// A name from Pieria's own tables, such as a profile's. Through this alias serde's derive
/// doesn't see a borrowed string, which would make a report readable only from data that lives
/// for the whole program; the field's own deserializer gives back the table's name instead.
type StaticName = &'static str;

/// The kind of container.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "lowercase"))]
pub enum Container {
    /// Matroska (`.mkv`, `.mka`, `.mks`).
    Matroska,
    /// WebM, Matroska's subset for the web.
    WebM,
    /// MP4 (`.mp4`, `.m4v`, `.m4a`) or another brand of the ISO base media file format.
    Mp4,
    /// QuickTime (`.mov`): a file whose major brand is `qt  `, or with no file type atom.
    QuickTime,
    /// An MPEG transport stream (`.ts`, `.m2ts`).
    MpegTs,
    /// An MPEG program stream (`.mpg`, `.mpeg`, `.vob`).
    MpegPs,
    /// Ogg (`.ogg`, `.oga`, `.opus`).
    Ogg,
    /// AVI (`.avi`).
    Avi,
    /// ASF (`.wmv`, `.wma`, `.asf`).
    Asf,
    /// A FLAC file (`.flac`).
    Flac,
    /// WAV (`.wav`), with its RF64 and BW64 forms for files past 4 GiB.
    Wave,
    /// AIFF or AIFF-C (`.aiff`, `.aif`, `.aifc`).
    Aiff,
    /// A WavPack file (`.wv`).
    WavPack,
    /// A Monkey's Audio file (`.ape`).
    Ape,
    /// A Musepack file (`.mpc`).
    Musepack,
    /// An MPEG audio file (`.mp3`, `.mp2`): frames of any layer, perhaps after an ID3v2 tag.
    Mp3,
    /// A raw AAC stream in ADTS frames (`.aac`).
    Adts,
    /// A raw AC-3 stream (`.ac3`).
    Ac3,
    /// A raw E-AC-3 stream (`.ec3`, `.eac3`).
    Eac3,
    /// A DTS stream, raw (`.dts`) or in a DTS-HD file wrapper (`.dtshd`).
    Dts,
    /// A raw TrueHD stream (`.thd`).
    TrueHd,
}

/// One stream.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Stream {
    /// Its place in [`Report::streams`], from 0.
    pub index: usize,
    /// The container's own number for it: Matroska's track number, MP4's track ID, or a
    /// transport stream's packet ID (PID), which a Blu-ray TrueHD stream shares with its AC-3
    /// stream. In a program stream, ffprobe's: 0x100 and the PES stream ID, or a stream's number
    /// in private stream 1.
    pub id: u64,
    /// Its codec.
    pub codec: Codec,
    /// Its language as the file gives it: a BCP 47 tag or an ISO 639-2 code.
    pub language: Option<String>,
    /// Its name, if it has one.
    pub title: Option<String>,
    /// Whether it's a default choice.
    pub default: bool,
    /// Whether it must be shown (forced subtitles).
    pub forced: bool,
    /// For the hard of hearing, if the file says.
    pub hearing_impaired: Option<bool>,
    /// For the visually impaired (audio description), if the file says.
    pub visual_impaired: Option<bool>,
    /// Commentary, if the file says.
    pub commentary: Option<bool>,
    /// How long the stream lasts, in nanoseconds, where the container says: Matroska's
    /// `DURATION` tag for its track, an MP4 track's edits or media header, an AVI stream's
    /// header, an Ogg stream's last granule position, or a transport stream's first and last
    /// presentation times and its last packet's length; a file without a container's own length.
    #[cfg_attr(feature = "serde", serde(default))]
    pub duration_ns: Option<u64>,
    /// Its bit rate in bits per second, as ffprobe's stream `bit_rate`, where a header or table
    /// gives it: the rate AC-3's, E-AC-3's or DTS's first frame names, in every container;
    /// PCM's rate times its channels times its depth; an MP4 track's sample sizes over its
    /// duration; MPEG audio's first frame's rate in Matroska and AVI; an AVI audio format's
    /// average; Vorbis's nominal rate in Ogg. `None` elsewhere, as where ffprobe estimates one
    /// or gives none (`docs/decisions/probe-report.md`).
    #[cfg_attr(feature = "serde", serde(default))]
    pub bit_rate: Option<u64>,
    /// What kind of stream it is, and its details.
    pub details: Details,
}

/// What kind of stream, and what's known about it.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(tag = "kind", rename_all = "lowercase"))]
pub enum Details {
    /// Pictures.
    Video(Video),
    /// Sound.
    Audio(Audio),
    /// Subtitles.
    Subtitle(Subtitle),
    /// Anything else, such as buttons or data.
    Other,
}

/// A video stream.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Video {
    /// Width of the pictures shown, after any cropping, in samples.
    pub width: u32,
    /// Height of the pictures shown, after any cropping, in samples.
    pub height: u32,
    /// The shape of each sample, width to height, if the stream or file says.
    pub sample_aspect_ratio: Option<(u32, u32)>,
    /// How far the file says to turn the pictures counterclockwise to show them, in whole degrees,
    /// as ffprobe's `rotation`: from an MP4 or QuickTime file's display matrix, or a Matroska
    /// track's projection. A phone's upright recording has -90, one held upside down -180.
    /// `None` where the file asks for nothing. `width` and `height` are the pictures' before
    /// they're turned.
    #[cfg_attr(feature = "serde", serde(default))]
    pub rotation: Option<i32>,
    /// Whether the pictures are shown as a mirror image: flipped top to bottom, then turned by
    /// `rotation`. ffprobe shows it only in the display matrix it prints, giving a picture
    /// flipped left to right a `rotation` of -180.
    #[cfg_attr(feature = "serde", serde(default))]
    pub mirrored: bool,
    /// The base frame rate, frames per second as a fraction, if the file or stream says: the
    /// rate of its commonest frame duration (Matroska's `DefaultDuration`, an MP4 track's
    /// commonest sample duration, the commonest gap between a transport stream's first
    /// presentation times, an AVI stream's header), as ffprobe's `r_frame_rate` for streams
    /// whose frames keep to one rate.
    pub frame_rate: Option<(u64, u64)>,
    /// The average frame rate, as ffprobe's `avg_frame_rate`, where the container's timing
    /// gives it exactly: an MP4 track's sample count over its samples' total duration,
    /// Matroska's `DefaultDuration`, an AVI stream's header, or a transport stream's codec
    /// timing (or its presentation times without one). `None` elsewhere, as for a Matroska
    /// track without `DefaultDuration`, where ffprobe works one out from the frames it reads
    /// (`docs/decisions/probe-report.md`).
    #[cfg_attr(feature = "serde", serde(default))]
    pub average_frame_rate: Option<(u64, u64)>,
    /// The codec's profile number: H.264's `profile_idc`, HEVC's `general_profile_idc`, AV1's
    /// `seq_profile`, VP9's `Profile`.
    pub profile: Option<u32>,
    /// The profile's name, for the profiles the codec's specification names.
    #[cfg_attr(
        feature = "serde",
        serde(deserialize_with = "crate::video::deserialize_profile_name")
    )]
    pub profile_name: Option<StaticName>,
    /// The codec's level number: H.264's and HEVC's `level_idc`, AV1's `seq_level_idx`. None
    /// for VP9, whose frames don't give one.
    pub level: Option<u32>,
    /// Bits per luma sample.
    pub bit_depth: Option<u8>,
    /// How chroma is sampled.
    pub chroma: Option<Chroma>,
    /// The colour description, in ITU-T H.273's code points.
    pub colour: Option<Colour>,
    /// The high dynamic range transfer, if the colour description names one.
    pub hdr: Option<Hdr>,
    /// Dolby Vision's configuration, if the file carries it.
    pub dolby_vision: Option<DolbyVision>,
    /// Whether HDR10+ dynamic metadata (SMPTE ST 2094-40) comes with the first frame, as an
    /// ITU-T T.35 message: in an H.264 or HEVC SEI message, an AV1 metadata OBU, or a Matroska
    /// block addition. HDR10 without it ([`Hdr::Pq`] alone, with or without a mastering
    /// display) leaves it false; so does a stream whose first frame wasn't read.
    #[cfg_attr(feature = "serde", serde(default))]
    pub hdr10_plus: bool,
    /// Whether the stream is interlaced, if it or the file says.
    pub interlaced: Option<bool>,
    /// Whether every sequence parameter set in an H.264 stream's configuration record and first frame has
    /// `frame_mbs_only_flag` set, and so codes nothing but whole frames: [`Video::interlaced`] says
    /// how its first picture is shown, and later ones may be otherwise only where this is false. Also false
    /// where none was read, and for the other codecs.
    #[cfg_attr(feature = "serde", serde(default))]
    pub frames_only: bool,
    /// Whether the configuration record carries no parameter sets, leaving them to the stream:
    /// some players won't start such a stream.
    pub parameter_sets_in_stream_only: bool,
    /// How many frames the decoder holds back to put them in output order, as ffprobe's
    /// `has_b_frames`: H.264's `max_num_reorder_frames` where its VUI gives it, HEVC's
    /// `sps_max_num_reorder_pics`. A keyframe's decode time comes this many frames before its
    /// presentation time where the container stores no decode times, as Matroska doesn't.
    pub reorder_frames: Option<u32>,
}

/// How chroma is sampled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "lowercase"))]
pub enum Chroma {
    /// Luma only.
    Monochrome,
    /// Chroma halved across and down.
    Yuv420,
    /// Chroma halved across.
    Yuv422,
    /// Chroma at full resolution.
    Yuv444,
}

/// A colour description, in ITU-T H.273's code points (2 is unspecified).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Colour {
    /// Colour primaries: 1 BT.709, 9 BT.2020.
    pub primaries: u8,
    /// Transfer characteristics: 1 BT.709, 16 PQ, 18 HLG.
    pub transfer: u8,
    /// Matrix coefficients: 1 BT.709, 9 BT.2020 non-constant.
    pub matrix: u8,
    /// Whether samples use the full range, if known.
    pub full_range: Option<bool>,
}

/// A high dynamic range transfer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "lowercase"))]
pub enum Hdr {
    /// SMPTE ST 2084, the perceptual quantizer: HDR10 and its relatives.
    Pq,
    /// Hybrid log-gamma.
    Hlg,
}

/// Dolby Vision's configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct DolbyVision {
    /// The profile: 5, 7, 8, 9, 10…
    pub profile: u8,
    /// The level.
    pub level: u8,
    /// What a player without Dolby Vision gets from the base layer: 0 nothing it can show
    /// right, 1 HDR10, 2 SDR, 4 HLG…
    pub compatibility: u8,
}

/// The first audio presentation in a DTS-HD file wrapper's AUPR-HDR chunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct DtsHdHeader {
    /// Presentation samples per second.
    pub sample_rate: u32,
    /// Number of coded frames, including priming and padding.
    pub frames: u32,
    /// Samples in one frame at this presentation's rate.
    pub samples_per_frame: u16,
}

/// An audio stream.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Audio {
    /// Samples per second, as decoded.
    pub sample_rate: Option<u32>,
    /// Channels, as decoded.
    pub channels: Option<u32>,
    /// Which speakers the channels feed, as a [`crate::speakers`] mask, where the codec's
    /// specification says.
    pub speakers: Option<u32>,
    /// Bits per sample, for codecs that have a set depth.
    pub bit_depth: Option<u8>,
    /// The codec's profile or kind.
    pub profile: Option<AudioProfile>,
    /// Samples at the start of the decoded audio that are the encoder's priming, to be dropped
    /// for gapless playback, where the codec's headers say: Opus's pre-skip, at 48 kHz.
    pub encoder_delay: Option<u32>,
    /// Whether it carries Dolby Atmos: told for E-AC-3 and TrueHD; `None` where it can't be
    /// told, as when TrueHD's two fields disagree.
    pub atmos: Option<bool>,
    /// Whether it carries DTS:X: told for DTS-HD Master Audio; `None` otherwise, and where its
    /// descriptor holds something not observed.
    pub dts_x: Option<bool>,
}

/// The kinds of the audio codecs that have them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum AudioProfile {
    /// AAC LC.
    AacLc,
    /// HE-AAC: AAC with SBR.
    HeAac,
    /// HE-AACv2: HE-AAC with parametric stereo.
    HeAacV2,
    /// AAC LD.
    AacLd,
    /// AAC ELD.
    AacEld,
    /// DTS's core alone.
    Dts,
    /// DTS ES.
    DtsEs,
    /// DTS 96/24.
    Dts96,
    /// DTS-HD High Resolution.
    DtsHdHra,
    /// DTS-HD Master Audio, with or without DTS:X ([`Audio::dts_x`]).
    DtsHdMa,
    /// DTS Express.
    DtsExpress,
}

/// A subtitle stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Subtitle {
    /// Whether it's text, rather than pictures.
    pub text: bool,
}

/// A chapter.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Chapter {
    /// Where it starts, in nanoseconds.
    pub start_ns: u64,
    /// Where it ends, in nanoseconds, if the file says.
    pub end_ns: Option<u64>,
    /// Its title, if it has one.
    pub title: Option<String>,
}

/// An attached file, or a picture such as a music file's front cover.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Attachment {
    /// Its file name; for a music file's picture, its description, often empty.
    pub name: String,
    /// Its media type, such as `font/ttf` or `image/jpeg`.
    pub media_type: String,
    /// Its size in bytes.
    pub size: u64,
    /// Its place among the streams as ffprobe numbers them, which lists attachments and pictures
    /// after the streams, in the file's order: [`Report::streams`]' length for the first. An MP4
    /// file whose user data comes before a track is numbered so too, where ffprobe numbers its
    /// covers at the user data's place (`docs/decisions/probe-report.md`).
    #[cfg_attr(feature = "serde", serde(default))]
    pub index: usize,
    /// Whether it's a picture ffprobe lists as a video stream marked `attached_pic`, such as a
    /// cover, rather than an attachment: a Matroska attachment of type `image/jpeg`,
    /// `image/png`, `image/gif` or `image/tiff`, and every picture of a FLAC, MP3 or MP4 file.
    #[cfg_attr(feature = "serde", serde(default))]
    pub attached_pic: bool,
}
