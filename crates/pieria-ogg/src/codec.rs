//! Which codec a logical stream carries, from its first packet, by the signatures the codecs'
//! own mappings into Ogg give that packet.

/// The codec of a logical stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OggCodec {
    /// Vorbis: an identification header, packet type 1 then `vorbis` (Vorbis I, 4.2.1).
    Vorbis,
    /// Opus: `OpusHead` (RFC 7845, 5.1).
    Opus,
    /// FLAC: 0x7F then `FLAC`, a mapping version, a header count and the native `fLaC` stream
    /// start with STREAMINFO (the Ogg mapping RFC 9639 describes).
    Flac,
    /// Speex: `Speex   `.
    Speex,
    /// Theora: 0x80 then `theora`.
    Theora,
    /// Anything else, such as a skeleton stream's `fishead`.
    Other,
}

/// The codec whose stream `packet` starts.
pub fn identify(packet: &[u8]) -> OggCodec {
    if packet.starts_with(b"\x01vorbis") {
        OggCodec::Vorbis
    } else if packet.starts_with(b"OpusHead") {
        OggCodec::Opus
    } else if packet.starts_with(b"\x7FFLAC") {
        OggCodec::Flac
    } else if packet.starts_with(b"Speex   ") {
        OggCodec::Speex
    } else if packet.starts_with(b"\x80theora") {
        OggCodec::Theora
    } else {
        OggCodec::Other
    }
}

/// The native FLAC stream start, `fLaC` and STREAMINFO, that FLAC's first Ogg packet carries
/// after its 9-byte mapping header (0x7F, `FLAC`, major and minor version, header count).
pub fn flac_stream_start(packet: &[u8]) -> Option<&[u8]> {
    packet
        .strip_prefix(b"\x7FFLAC")
        .and_then(|rest| rest.get(4..))
        .filter(|rest| rest.starts_with(b"fLaC"))
}
