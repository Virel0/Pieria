# Blu-ray LPCM's header, as observed

On Blu-ray, uncompressed audio (stream type 0x80) carries a 4-byte header at the start of each
PES packet's data, before the samples. The Blu-ray Disc Association's specification defines
it and isn't free, so `pieria_headers::lpcm_bluray` reads it as observed here.

No specification text was consulted. The model that wrote this code may have met descriptions
of this header in its training; every field read is one confirmed below.

## Files observed

- **ffmpeg's `pcm_bluray` encoder,** muxed as Blu-ray transport streams: every channel layout it
  accepts (mono, stereo, 3.0, 4.0, quad, 5.0, 5.1, 7.0, 7.1), each at 48, 96 and 192 kHz, from
  16-bit and 32-bit sources: 60 files.
- **A Blu-ray authored stream** in 5.1 at 48 kHz, 16-bit, linked from the Kodi wiki's samples
  page and used locally only.

ffprobe, used as a black box, reported each stream's rate, channels and bits. As ffmpeg both
wrote and read the encoded files, each field was also checked against the sizes of the data
itself, which don't depend on how anything interprets the header.

## Fields

| Bits | Observed | Confirmed by |
|---|---|---|
| 16 | the size, in bytes, of the samples after the header | the PES packet's data less the 4 header bytes, in every packet |
| 4 | a channel code | ffprobe's channels: 1 mono, 3 stereo, 4 3.0, 6 4.0, 7 quad, 8 5.0, 9 5.1, 10 7.0, 11 7.1 |
| 4 | a rate code | ffprobe's rate: 1 48 kHz, 4 96 kHz, 5 192 kHz |
| 2 | a depth code | ffprobe's bits: `01` 16 bits, `11` 24 bits (ffmpeg's 32-bit source was written as 24) |
| 6 | 0 | not interpreted |

**The sizes confirm all three codes together.** In every one of the 20,895 packets of the 61
files, the size equals a whole number of samples × the channels, with an odd count padded to the
next even one × 2 bytes for 16 bits or 3 for 24. That number of samples, at the coded rate,
lasts the packet's duration, within the clock's rounding. The padding shows in the sizes: mono
takes as many bytes as stereo, 3.0 as many as 4.0, 5.0 as 5.1 and 7.0 as 7.1.

Other codes, and nonzero low bits, weren't seen and are refused. The channel codes were
observed with their counts, not their speakers, so no speaker positions are given.
