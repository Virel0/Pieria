Decision: Pieria reads AAC in LATM, with LOAS's sync layer, as ffmpeg's decoder reads it
(`docs/observations/aac-latm.md`), and names it apart from AAC, as ffprobe does: `aac_latm`
(`Codec::AacLatm`). The parser is `pieria_headers::latm`. It reads versions 0 and 1 of the
StreamMuxConfig, in the element or given apart, and frame length types 0 and 1. It reads past
the buffer fullness, other data's length and the CRC. Each element's payload runs from its start
to the element's end, and an element is refused when its payload length runs past that end or
ends more than 256 bits before it. Only the first of several subframes is read. Refused, as
ffmpeg refuses them: several programs or layers, version 1's second bit set, and frame length
types 2 to 7. Version 0's AudioSpecificConfig ends after the config itself, with no SBR or
parametric stereo extension read after it.

Where it's found and what reads it:

- **Transport streams:** stream type 0x11 is AAC in LATM, and so is any stream named AAC whose
  first packet starts with LOAS frames, or private data (type 0x06) without another codec's
  descriptor that does, as ffprobe names them (`docs/observations/aac-latm.md`); ADTS under
  type 0x11 is AAC. The probe describes it from the
  stream's config and the first frames in its first PES packets, as for ADTS: profile, rate and
  channels by `aac-he-signalling.md`'s rules, from the config and the first frame. The audio
  jobs decode its LOAS frames one at a time. A frame right after the one before is taken as it
  is; any other, as after damage, only when another sync word, or the stream's end, follows it
  where its length says, so that a sync word in damaged data isn't taken for a frame. Bytes
  that start no frame are stepped over one at a time. The probe finds frames the same way.
- **Matroska:** an `A_MS/ACM` track whose WAVEFORMATEX has format tag `0x1602`, as ffmpeg's
  copy writes LATM, is AAC in LATM. The AudioSpecificConfig after the WAVEFORMATEX is the
  config until the frames carry one. The codec ID `A_AAC/LATM` stays plain AAC, as ffmpeg
  reads it.
- **Copying:** the remux job writes LATM's LOAS frames into MPEG-TS as they are, with stream type
  0x11 in private stream 1's PES packets, as ffmpeg's HLS muxer does, byte for byte. fMP4
  refuses it, as ffmpeg's MP4 muxer does.

The stream's config is the first one a later element repeats, within the first MiB of a
transport stream, or else the first whose own element's frame decodes with it, or else the
first a decoder can be made from; in Matroska, the one the track stores. A stream without one
in its first MiB is refused. Frames before the first element's config decode with the stream's,
as ffmpeg decodes them where it found one ahead. Configs are told apart by what the decoder is
made from: object type, rates, channels, and whether SBR or parametric stereo is signalled
present. So a stored config with SBR's extension saying there's none and the elements' version
0 configs, which can't carry it, are one stream.

An element that doesn't read (a field past its end, a config refused, or one using what isn't
decoded) is stepped over as damage, the stream's config kept in force. So is an element whose
config is unlike the stream's, as damage can make one. Until a frame has decoded, a config
unlike the stream's replaces it instead, as the stream's may have come from a damaged element;
if that element's frame then doesn't decode, the config before comes back, as ffmpeg decodes on
with it. A second config like the first unlike one, with none of the stream's own between, is a
change of stream: the stream ends as unsupported, so that a host hands it to ffmpeg. ffmpeg
changes rate or channels and goes on, which an audio job's blocks can't follow, and a shorter
stream is never given instead.

SBR whose explicit output rate isn't twice the core's is refused, as in MP4. ffmpeg decodes it
to other samples when the rate is above the core's, and without doubling the rate when it
isn't. The probe reports the rate ffprobe reports: twice the core's in the first case, the
core's in the second.

On damaged streams (packets left out, config bits flipped, false sync words, sync words
cleared: 221 cases in `crates/pieria-audio/tests/files/latm-damage.txt`), Pieria keeps at least
as many frames as ffmpeg, decoded as without the damage, in every case: 4,108 against ffmpeg's
3,879. Two of them flip a config's object type to 3 (AAC SSR), whose LC frames ffmpeg decodes
as LC's; since 2026-12-08 Pieria's decoder does the same, as it does under ADTS, MP4 and
Matroska (`docs/observations/aac-latm.md`, "Damage"). Frames are counted by their samples, whatever rate
they were decoded at, as ffmpeg's are: a first config flipped to 32000 Hz decodes the undamaged
samples at that rate, in ffmpeg and in Pieria.

Why: DVB broadcasts carry AAC this way, and recordings of them reach Melete's libraries as
transport streams and as Matroska files made from them by ffmpeg. The standard is paid, so the
layout comes from observation, as `mp3-and-aac-sources.md` decided for AAC. Reading only what
ffmpeg reads, and refusing what it refuses, keeps Pieria's audio and reports the same as those
Melete gets from ffmpeg today. Naming LATM apart from AAC keeps a host from copying it where AAC
goes: MP4 can't carry it. Refusing a changed config keeps an audio job's rate and channels fixed
without cutting it short.

Date: 2026-12-07
