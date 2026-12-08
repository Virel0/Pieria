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

- **Transport streams:** stream type 0x11 is AAC in LATM. The probe describes it from the
  first config and the first frames in its first PES packets, as for ADTS: profile, rate and
  channels by `aac-he-signalling.md`'s rules, from the config and the first frame. The audio
  jobs decode its LOAS frames one at a time: one whose element doesn't decode is stepped over
  whole, and bytes that start no frame one at a time.
- **Matroska:** an `A_MS/ACM` track whose WAVEFORMATEX has format tag `0x1602`, as ffmpeg's
  copy writes LATM, is AAC in LATM. The AudioSpecificConfig after the WAVEFORMATEX is the
  config until the frames carry one. The codec ID `A_AAC/LATM` stays plain AAC, as ffmpeg
  reads it.
- **Copying:** the remux job writes LATM's LOAS frames into MPEG-TS as they are, with stream type
  0x11 in private stream 1's PES packets, as ffmpeg's HLS muxer does, byte for byte. fMP4
  refuses it, as ffmpeg's MP4 muxer does.

Frames before a stream's first config decode with that config. In a transport stream it's
found by reading ahead, as ffmpeg finds it; in Matroska it's the one the track stores. Two
choices differ from ffmpeg's:

- **A config describing another stream** (another rate, channels or object type) mid-stream
  makes its elements stepped over, as an ADTS frame whose header differs from the stream's
  is. ffmpeg reconfigures and goes on at the new rate, which an audio job's blocks can't
  follow.
- **SBR whose explicit output rate isn't twice the core's** is refused, as in MP4. ffmpeg
  decodes it to other samples when the rate is above the core's, and without doubling the rate
  when it isn't. The probe reports the rate ffprobe reports: twice the core's in the first
  case, the core's in the second.

Why: DVB broadcasts carry AAC this way, and recordings of them reach Melete's libraries as
transport streams and as Matroska files made from them by ffmpeg. The standard is paid, so the
layout comes from observation, as `mp3-and-aac-sources.md` decided for AAC. Reading only what
ffmpeg reads, and refusing what it refuses, keeps Pieria's audio and reports the same as those
Melete gets from ffmpeg today. Naming LATM apart from AAC keeps a host from copying it where AAC
goes: MP4 can't carry it. Stepping over a changed config keeps an audio job's rate and channels
fixed, as they are for ADTS.

Date: 2026-12-07
