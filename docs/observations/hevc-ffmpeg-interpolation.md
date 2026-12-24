# Where ffmpeg's HEVC interpolation leaves H.265, as observed

H.265's fractional sample interpolation (8.5.3.3.3) filters across and then down with exact sums.
At half a sample both ways the prediction reaches 33,150 at 8 bits, more than a signed 16-bit
number holds, where the samples are white wherever the signs of the filter's taps across and
down agree and black elsewhere. That is a pattern which repeats every 8 samples.

## Method

The crate's test-only writer (`src/craft/random.rs`) made 200 Main streams of 32x32: a first
picture of PCM blocks holding that pattern, then random P, B and I pictures. Each was decoded by
Pieria with exact predictions and with predictions wrapped to 16 bits, by ffmpeg 9.0.2 with its
vector code and with its C code alone (`-cpuflags 0`), and by a hardware decoder through ffmpeg,
and the frames were compared byte for byte. ffmpeg's source was not read.

## What was seen

161 streams don't reach the case: all five decode them alike. Of the 39 that do:

| Decoder | Gives the exact samples | Gives the wrapped ones | Gives others |
|---|---|---|---|
| Hardware | 39 | 0 | 0 |
| ffmpeg, vector code (aarch64) | 38 | 0 | 1 |
| ffmpeg, C code | 32 | 5 | 2 |

Pieria gives the exact samples. The committed stream `random-steep` is one that all of them
decode to those.

Date: 2026-12-23
