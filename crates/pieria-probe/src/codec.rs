//! Codecs by Pieria's own names, and the container IDs that name them.

/// A codec.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Codec {
    /// H.264 (AVC).
    H264,
    /// H.265 (HEVC).
    Hevc,
    /// AV1.
    Av1,
    /// VP9.
    Vp9,
    /// VP8.
    Vp8,
    /// MPEG-2 video.
    Mpeg2Video,
    /// MPEG-1 video.
    Mpeg1Video,
    /// MPEG-4 Part 2 video (DivX, Xvid).
    Mpeg4Part2,
    /// VC-1.
    Vc1,
    /// AAC.
    Aac,
    /// AC-3 (Dolby Digital).
    Ac3,
    /// E-AC-3 (Dolby Digital Plus).
    Eac3,
    /// Dolby TrueHD.
    TrueHd,
    /// DTS, DTS-HD or DTS Express.
    Dts,
    /// DTS-UHD, DTS:X's streaming format.
    DtsUhd,
    /// MP3.
    Mp3,
    /// MPEG-1 Layer II audio.
    Mp2,
    /// Opus.
    Opus,
    /// Vorbis.
    Vorbis,
    /// FLAC.
    Flac,
    /// ALAC (Apple Lossless).
    Alac,
    /// Uncompressed PCM.
    Pcm,
    /// SubRip text subtitles.
    SubRip,
    /// Advanced SubStation Alpha.
    Ass,
    /// SubStation Alpha.
    Ssa,
    /// WebVTT.
    WebVtt,
    /// Blu-ray's picture subtitles (PGS).
    Pgs,
    /// DVD's picture subtitles.
    VobSub,
    /// DVB's picture subtitles.
    DvbSub,
    /// A codec Pieria doesn't name, by the container's ID for it.
    Other(String),
}

impl Codec {
    /// The codec a Matroska codec ID names (the Matroska codec specifications).
    pub fn from_matroska(id: &str) -> Self {
        match id {
            "V_MPEG4/ISO/AVC" => Self::H264,
            "V_MPEGH/ISO/HEVC" => Self::Hevc,
            "V_AV1" => Self::Av1,
            "V_VP9" => Self::Vp9,
            "V_VP8" => Self::Vp8,
            "V_MPEG2" => Self::Mpeg2Video,
            "V_MPEG1" => Self::Mpeg1Video,
            "V_MPEG4/ISO/ASP" | "V_MPEG4/ISO/SP" | "V_MPEG4/ISO/AP" => Self::Mpeg4Part2,
            "A_AC3" => Self::Ac3,
            "A_EAC3" => Self::Eac3,
            "A_TRUEHD" => Self::TrueHd,
            "A_DTS" | "A_DTS/EXPRESS" | "A_DTS/LOSSLESS" => Self::Dts,
            "A_MPEG/L3" => Self::Mp3,
            "A_MPEG/L2" => Self::Mp2,
            "A_OPUS" => Self::Opus,
            "A_VORBIS" => Self::Vorbis,
            "A_FLAC" => Self::Flac,
            "A_ALAC" => Self::Alac,
            "A_PCM/INT/LIT" | "A_PCM/INT/BIG" | "A_PCM/FLOAT/IEEE" => Self::Pcm,
            "S_TEXT/UTF8" | "S_TEXT/ASCII" => Self::SubRip,
            "S_TEXT/ASS" | "S_ASS" => Self::Ass,
            "S_TEXT/SSA" | "S_SSA" => Self::Ssa,
            "S_TEXT/WEBVTT" => Self::WebVtt,
            "S_HDMV/PGS" => Self::Pgs,
            "S_VOBSUB" => Self::VobSub,
            "S_DVBSUB" => Self::DvbSub,
            aac if aac.starts_with("A_AAC") => Self::Aac,
            other => Self::Other(other.to_owned()),
        }
    }

    /// Whether subtitles of this codec are text, rather than pictures.
    pub fn is_text(&self) -> bool {
        matches!(self, Self::SubRip | Self::Ass | Self::Ssa | Self::WebVtt)
    }
}
