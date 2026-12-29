//! Codecs by Pieria's own names, and the container IDs that name them.

/// A codec.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "lowercase"))]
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
    /// AAC in LATM, with or without LOAS's sync layer, as DVB broadcasts carry it: named apart
    /// from AAC, as ffprobe names it (`aac_latm`), since a container that carries AAC can't
    /// take it as it is.
    #[cfg_attr(feature = "serde", serde(rename = "aac_latm"))]
    AacLatm,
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
    /// MPEG-1 Layer I audio.
    Mp1,
    /// Opus.
    Opus,
    /// Vorbis.
    Vorbis,
    /// FLAC.
    Flac,
    /// Speex, named in Ogg files but not described.
    Speex,
    /// Theora video, named in Ogg files but not described.
    Theora,
    /// ALAC (Apple Lossless).
    Alac,
    /// WavPack.
    WavPack,
    /// Monkey's Audio.
    Ape,
    /// Musepack.
    Musepack,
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
    /// 3GPP timed text (`tx3g`), MP4's text subtitles.
    MovText,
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
            "A_MPEG/L1" => Self::Mp1,
            "A_OPUS" => Self::Opus,
            "A_VORBIS" => Self::Vorbis,
            "A_FLAC" => Self::Flac,
            "A_ALAC" => Self::Alac,
            "A_WAVPACK4" => Self::WavPack,
            "A_PCM/INT/LIT" | "A_PCM/INT/BIG" | "A_PCM/FLOAT/IEEE" => Self::Pcm,
            "S_TEXT/UTF8" | "S_TEXT/ASCII" => Self::SubRip,
            "S_TEXT/ASS" | "S_ASS" => Self::Ass,
            "S_TEXT/SSA" | "S_SSA" => Self::Ssa,
            // WebM's name for WebVTT, which ffmpeg writes.
            "S_TEXT/WEBVTT" | "D_WEBVTT/SUBTITLES" | "D_WEBVTT/CAPTIONS" => Self::WebVtt,
            "S_HDMV/PGS" => Self::Pgs,
            "S_VOBSUB" => Self::VobSub,
            "S_DVBSUB" => Self::DvbSub,
            aac if aac.starts_with("A_AAC") => Self::Aac,
            other => Self::Other(other.to_owned()),
        }
    }

    /// The codec an MP4 or QuickTime sample description names by its `format`, with the object
    /// type from its `esds` where the format leaves the codec to it (`mp4a`, `mp4v`). The codes
    /// are MP4RA's registered ones, Apple's QuickTime File Format's, and those of the codecs'
    /// own specifications for carriage in MP4.
    pub fn from_mp4(format: [u8; 4], object_type: Option<u8>) -> Self {
        match (&format, object_type) {
            (b"avc1" | b"avc3" | b"dvav" | b"dva1", _) => Self::H264,
            (b"hvc1" | b"hev1" | b"dvh1" | b"dvhe", _) => Self::Hevc,
            (b"av01" | b"dav1", _) => Self::Av1,
            (b"vp09", _) => Self::Vp9,
            (b"vp08", _) => Self::Vp8,
            (b"vc-1", _) => Self::Vc1,
            (b"mp4v", Some(0x20)) => Self::Mpeg4Part2,
            (b"mp4v", Some(0x60..=0x65)) => Self::Mpeg2Video,
            (b"mp4v", Some(0x6A)) | (b"m1v ", _) => Self::Mpeg1Video,
            (b"mp4a", Some(0x40 | 0x66..=0x68)) => Self::Aac,
            // MPEG-2 and MPEG-1 audio (ISO/IEC 13818-3 and 11172-3, by MP4RA's registry), which
            // ffprobe names MP3 whatever their layer.
            (b"mp4a", Some(0x69 | 0x6B)) => Self::Mp3,
            (b"mp4a", Some(0xA5)) | (b"ac-3", _) => Self::Ac3,
            (b"mp4a", Some(0xA6)) | (b"ec-3", _) => Self::Eac3,
            (b"mp4a", Some(0xA9)) | (b"dtsc" | b"dtsh" | b"dtsl" | b"dtse", _) => Self::Dts,
            (b"dtsx" | b"dtsy", _) => Self::DtsUhd,
            (b"mlpa", _) => Self::TrueHd,
            (b".mp3", _) => Self::Mp3,
            (b"Opus", _) => Self::Opus,
            (b"fLaC", _) => Self::Flac,
            (b"alac", _) => Self::Alac,
            (
                b"lpcm" | b"sowt" | b"twos" | b"in24" | b"in32" | b"fl32" | b"fl64" | b"raw "
                | b"ipcm" | b"fpcm",
                _,
            ) => Self::Pcm,
            (b"tx3g" | b"text", _) => Self::MovText,
            // DVD subtitles, with the object type ffmpeg writes for them (observed).
            (b"mp4s", Some(0xE0)) => Self::VobSub,
            (b"wvtt", _) => Self::WebVtt,
            (b"mp4a" | b"mp4v", Some(oti)) => {
                Self::Other(format!("{}.{oti:02X}", String::from_utf8_lossy(&format)))
            }
            _ => Self::Other(String::from_utf8_lossy(&format).into_owned()),
        }
    }

    /// Whether subtitles of this codec are text, rather than pictures.
    pub fn is_text(&self) -> bool {
        matches!(
            self,
            Self::SubRip | Self::Ass | Self::Ssa | Self::WebVtt | Self::MovText
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_webms_webvtt_as_webvtt() {
        for id in ["S_TEXT/WEBVTT", "D_WEBVTT/SUBTITLES", "D_WEBVTT/CAPTIONS"] {
            assert_eq!(Codec::from_matroska(id), Codec::WebVtt, "{id}");
            assert!(Codec::from_matroska(id).is_text());
        }
    }
}
