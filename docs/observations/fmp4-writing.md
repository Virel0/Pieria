# Fragmented MP4 for HLS, as ffmpeg writes it

Melete's copy-to-HLS job has ffmpeg write HEVC (and transcoded HDR) as fMP4 segments: an init
segment, then a chunk per key frame. `pieria-fmp4` writes the same bytes. Its movie, track, media
and handler headers come from Apple's QuickTime File Format, and its sample descriptions from
3GPP TS 26.244 and ETSI TS 102 366. The rest is defined only in ISO/IEC 14496-12, which is paid:
the file and segment type brands, the movie extends box (`mvex`, `trex`) and the movie fragment
(`moof`, `mfhd`, `traf`, `tfhd`, `tfdt`, `trun`). Those were written as observed here, in the
forms `docs/observations/mp4-fragments.md` already confirmed for reading.

No ISO text, and no transcription of it, was consulted. The model that wrote this code had met
descriptions of these boxes in its training. Every value written is one ffmpeg's output showed.

## Files observed

ffmpeg 9.0.2's HLS muxer, with the job's options: `-copyts`, `-hls_segment_type fmp4`,
`-hls_time 0.001`, `-output_ts_offset 10.000`, and segment options
`avoid_negative_ts=disabled:use_editlist=0:movflags=+skip_sidx+frag_discont`. The inputs were
Matroska files ffmpeg made from generated picture and tone:
- HEVC from x265, with B-frames, tagged `hvc1`, with AAC, AC-3 in stereo and 5.1, E-AC-3 in 5.1,
  FLAC at 16 and 24 bits, Opus, ALAC at 16 and 24 bits, and MP3;
- FLAC and ALAC alone at 64000, 65535, 88200, 96000, 176400 and 192000 Hz;
- H.264 from x264, with and without B-frames, with AAC, from Matroska and from MP4;
- pieria-headers' Dolby Vision 8.4 test file, tagged `dvh1` with `-strict unofficial`;
- HEVC with AAC again with `-hls_time 2`, so chunks hold several key frames.

Apple's `avconvert` and `afconvert` have no fragmented output, so Apple's writer wasn't observed
here. The forms its AVAssetWriter writes are among those `mp4-fragments.md` records reading.

## The init segment

| Box | Observed |
|---|---|
| `ftyp` | major brand `iso5`, minor version 512, compatible `iso5`, `iso6`, then `dby1` when a track is AC-3, E-AC-3 or Dolby Vision, then `mp41` |
| `moov` | `mvhd`, a `trak` per stream, `mvex`, then `udta` holding ffmpeg's encoder tag |
| `mvhd` | version 0; creation and modification times 0; time scale 1000 from Matroska (1536000 from an MP4 source); duration 0; rate, volume and matrix at Apple's defaults. The next track ID was 2 with one track and with two |
| `tkhd` | version 0, flags 3; times and duration 0; layer 0; alternate group 0 for video, 1 for audio; volume 0 for video, 1.0 for audio; the unity matrix; the picture's width and height in 16.16, 0 for audio |
| `edts` | none, as `use_editlist=0` asks |
| `mdhd` | version 0; times and duration 0; the track's time scale (16000 for video from Matroska's millisecond times, the sample rate for audio); language `und` |
| `hdlr` | `vide` or `soun`, named `VideoHandler` or `SoundHandler` with a closing zero byte, or the source's handler name when it had one |
| `vmhd`, `smhd` | flags 1 and zeros; zeros |
| `dinf` | one `url ` reference with flag 1: the data is in this file |
| `stbl` | `stsd` with one description, then `stts`, `stsc`, `stsz` and `stco`, all empty |
| `mvex` | one `trex` per track: its ID, description 1, then a default duration, size and flags of 0. No `mehd` |

A video description holds 3GPP's fixed fields: 72 dpi, one frame per sample, depth 24, and the
source's encoder name as compressor name. Then its configuration (`hvcC`, `avcC`), the Dolby
Vision box for `dvh1` (`dvvC` for profile 8), and boxes taken from the source: `fiel`, `pasp`,
`colr`, `btrt`.

An audio description holds the channels (6 for 5.1 AC-3), a sample size of 16 for lossy codecs
and the source's bits (24) for FLAC and ALAC, and the rate in 16.16. A rate above 65535 Hz was
halved until it fit: 88200 and 176400 gave 44100, 96000 and 192000 gave 48000, while 65535 and
64000 stayed. The media header kept the real rate. Then the configuration box: `esds` for AAC and
MP3 (object type 0x6B), `dac3`, `dec3`, `dfLa`, `alac` (version, flags, then the magic cookie) or
`dOps`.

## The chunks

Each chunk is a `styp`, a `moof` and one `mdat` after it.

| Box | Observed |
|---|---|
| `styp` | major brand `msdh`, minor version 0, compatible `msdh` and `msix` |
| `mfhd` | version 0; the sequence number, 1 in the first chunk and one more in each after |
| `traf` | one per track with samples in the chunk, video's first; each track's samples follow one another in `mdat` in the same order |
| `tfhd` | version 0, flags 0x020038: the base is the movie fragment's start, and a default duration, size and flags follow. The defaults are the first sample's duration and size, and the flags of the samples after it |
| `tfdt` | version 1, the first sample's decode time in 64 bits: its time in the source plus the 10 s offset, in the track's ticks. With B-frames video started at 9.917 s, and AAC with its priming at 9.979 s |
| `trun` | version 0. Flag 0x1 always: a data offset from the movie fragment's start to the run's first byte. 0x4 when the first sample's flags differ from the default, as a key frame's do. 0x100, 0x200 and 0x800 when any sample's duration, size or composition offset differs from the default or from 0; otherwise the field is left out of every sample |

Sample flags were 0x02000000 for a key frame and every audio frame, and 0x01010000 for any other
video frame. Bit 0x10000 is the one `pieria-mp4` reads as "not a key frame".

With `-hls_time 2`, where a chunk holds several key frames, the run had flags 0xF01: every
sample's flags in the run (0x400) instead of the first's. `pieria-mp4` refuses that flag, as only
one writer was seen using it, so `pieria-fmp4` doesn't write it.

## How it was checked

`pieria-fmp4`, given the samples `pieria-mp4` reads from ffmpeg's output for nine of these files,
wrote every one of their 25 chunks byte for byte. Its init segments have ffmpeg's boxes with
ffmpeg's bodies, but for four differences kept on purpose:
- no `udta`;
- the next track ID is one more than the highest, as the QuickTime File Format describes it;
- the compressor name is empty;
- the handler names are always ffmpeg's own.

ffprobe lists the same 388 packets in ffmpeg's files and Pieria's: the same presentation and
decode times, durations, flags, sizes and MD5 checksums. It lists the same streams, with only
the encoder tag and source handler name missing.

## The configuration boxes, from Matroska and the frames

Matroska keeps some codecs' setup in another form than MP4, and AC-3 and E-AC-3 carry theirs in
every frame. `pieria-fmp4`'s `setup` builds each box from the free specifications where they
define it (ETSI TS 102 366 for `dac3` and `dec3`, the Opus and FLAC encapsulations for `dOps`
and `dfLa`), and was checked against the box ffmpeg wrote for the same stream:
- `dac3` and `dec3` from the stream's first frame;
- `dOps` from Matroska's `OpusHead`;
- `dfLa` from Matroska's `fLaC` marker and metadata blocks. ffmpeg keeps the STREAMINFO block
  alone and marks it as the last, though Matroska's data may hold more blocks;
- `alac` from Matroska's 24-byte magic cookie: ffmpeg writes a version and flags of 0, then
  the cookie as it is;
- `esds` from Matroska's AudioSpecificConfig, with the layout in `aac-setup-data.md`. ffmpeg
  gives the track's ID as the ES ID, writes the stream type byte as 0x15 and a buffer size of 0,
  and gives a peak and average bit rate of 0 when the source doesn't state one (Matroska's
  AAC). For MP3 it gave the source's bit rate for both, with no decoder-specific information.

Every box built was ffmpeg's, byte for byte, for 18 streams:
- the seven in `crates/pieria-fmp4/tests/files`;
- 11 made for this check only: Opus in stereo and 5.1 (mapping family 1), FLAC in 5.1 and at
  96 kHz in 24 bits, ALAC in stereo, AAC in 5.1 and 7.1, AC-3 in stereo at 44.1 kHz and in 5.1
  at 448 kbit/s, and E-AC-3 in stereo at 32 kHz and in 5.1 at 640 kbit/s.

ffmpeg's `dec3` data rate was the frame's bit rate in kbit/s in each of these. With dependent
substreams, which ffmpeg's encoder doesn't make, Pieria sums the access unit's frames: the
stream's rate, as F.6 asks.
