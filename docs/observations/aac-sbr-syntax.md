# The rest of SBR's layout, as observed

`aac-sbr.md` recorded the header, a single channel's data, a coupled pair and the field widths
of the time grids. This file records what a reader of every frame needs beyond that, observed
with crafted frames decoded by ffmpeg 9.0.2 (`-c:a aac`) and Apple's AudioToolbox (through
`afconvert`). SBR is defined only by the paid ISO/IEC 14496-3, which wasn't read, nor any
transcription of it or any decoder's source. The model that wrote this had met descriptions of
the layout in its training and used them only to choose what to try.

`crates/pieria-aac/src/tables/sbr_layout_measure.py` makes every check below and measures the
one new code book; it takes about 25 seconds, and a second run printed the same and wrote the
same file.

## The method

Two streams that code the same thing in two ways decode to the same samples, bit for bit, in
a decoder that reads both as written. So each check compares whole outputs: the frames under
test against frames whose layout is already known, in each decoder. A field read one bit wide
or narrow throws every later field off, and the outputs differ.

The frames are `aac-sbr.md`'s: a 24000 Hz core of lines of 1 or -1 with signs drawn per frame,
then the SBR data in a fill element, start 8 and stop 8, so 12 high-resolution bands, 6 low and
three or four noise bands.

## The first bit of a channel's data

`aac-sbr.md` saw this bit 0 in every frame. When it is 1, more bits follow, then the time grid:

- **A single channel:** 4 bits. With 0 to 9 bits of zeros and of ones after a set bit, only 4
  decoded as the frame with the bit clear, in both decoders.
- **A channel pair:** 8 bits, the same way (4 to 11 tried), before the coupling bit.

What the bits say wasn't found: any value decodes alike.

## A pair coded apart

With the coupling bit clear, each field comes for both channels before the next: the first
channel's grid, the second's, both delta directions, both sets of inverse filtering modes, both
channels' envelopes, both channels' noise floors, both sinusoid flags and their bands, then the
extended data flag. Each channel then decoded exactly as the same data in a single channel's
frame over the same core, in both decoders. Two other orders, envelopes and noise floors a
channel at a time, and everything a channel at a time, decoded as neither.

## A coupled pair's noise floors

The second channel's noise floors are balances, as its envelopes are (`aac-sbr.md`); what they
do to each channel's noise is for the change that decodes SBR. Their books don't follow the
header's step size:

- **Across frequency:** a 5-bit raw value, then codewords from `BALANCE_3_FREQUENCY`, the
  3 dB balance book, under 1.5 dB and 3 dB headers. Three runs of steps coded with it decoded
  as the same values coded across time; with the 1.5 dB balance book one of the three did (its
  short codewords are the same), and with the noise floor book none.
- **Across time:** a book of its own, `NOISE_BALANCE_TIME` (`tables/sbr_noise_balance.rs`).

ffmpeg takes raw values from 0 to 15 and refuses 16 and up ("noise_facs_q 32 is invalid" for
16: it reports twice the value).

### The book across time

The script searched the code tree as `aac-sbr-tables.md` searched the others, with an exact
test: a prefix is a codeword when a frame coding it in the first noise band, across time from a
known value, decodes as the same frame coding the value it reaches across frequency, the other
bands unmoved. The base value is 6, or 12 or 2 for steps 6 cannot reach within ffmpeg's 0 to
15. A prefix that matches no value is split in two.

The book has 25 codewords for steps -12 to 12, its Kraft sum exactly 1. `0` is 0, `10` is -1
and `110` is +1, the other way round from the envelope balance book across time; the steps from
3 to 12 and -3 to -12 are 8 bits each. Every codeword decodes as its value again in the second
of two noise envelopes, under a 1.5 dB header and under a 3 dB one, in both decoders.

## Envelopes

- **Count:** ffmpeg refuses a frame of more than five envelopes ("too many SBR envelopes in
  FIXFIX type SBR frame: 8", and "in VARVAR type SBR frame: 6" and 7); five in class 3 decode.
- **One envelope:** a class 0 frame's only envelope is in 1.5 dB steps under a 3 dB header
  (`aac-sbr.md`); in classes 1 to 3 it follows the header: under a 3 dB header, 3 dB coding
  decoded as the same values in 1.5 dB coding under a 1.5 dB header, in both decoders.
- **One envelope's balances** in a coupled pair are in 1.5 dB steps under either header too:
  the same 1.5 dB balance codewords decode alike under both.

## The header's defaults

A header without its first extra fields decodes as frequency scale 2, alter scale 1 and noise
bands 2; without its second, as limiter bands 2, limiter gains 2, interpolation 1 and smoothing
mode 1 (no smoothing). Each was the only one of the 32 or 64 settings sent explicitly that
decoded alike. A later header without the extra fields goes back to these defaults rather than
keeping the last header's.

## Extension type 14

A fill element whose extension type is 14 instead of 13 holds 10 bits, then the same SBR data:
ffmpeg decodes it as type 13 after 10 bits, whatever their value (four values tried), and after
0, 8, 9, 11 or 12 bits decodes it otherwise. AudioToolbox gives no output for such a stream.

## Extended data

With the extended data flag set, a 4-bit count, or 15 and 8 more bits, then that many bytes of
zeros, to the fill element's end: both decoders decode the frames as without the extended data,
for 1 to 35 bytes. Neither reads past the element, so where the extended data ends doesn't show;
parametric stereo is what reads it.

## Apple's frames

`crates/pieria-aac/tests/files/` holds four HE-AAC files from Apple's encoder (`make.sh`): mono
chirps at 44100 Hz and stereo clicks, noise and tones at 48000, 32000 and 24000 Hz. The reader's
test reads all 38 of their SBR payloads with this layout to within their fill element's last
byte: 29, 16, 14 and 6 channels of frame classes 0 to 3, and 20 coupled pairs.

## What sbr_layout_measure.py printed

```
bits after a set first bit, single channel: [4]
pair, field by field, first bits 0: both channels as mono: [True, True]
pair, field by field, first bits 10: both channels as mono: [True, True]
pair, field by field, first bits 11: both channels as mono: [True, True]
pair, envelopes and noise floors a channel at a time, first bits 0: both channels as mono: [False, False]
pair, envelopes and noise floors a channel at a time, first bits 10: both channels as mono: [False, False]
pair, envelopes and noise floors a channel at a time, first bits 11: both channels as mono: [False, False]
pair, a channel at a time, first bits 0: both channels as mono: [False, False]
pair, a channel at a time, first bits 10: both channels as mono: [False, False]
pair, a channel at a time, first bits 11: both channels as mono: [False, False]
bits after a set first bit, pair: [8]
header without its first extra fields decodes as: [(2, 1, 2)]
header without its second extra fields decodes as: [(2, 2, 1, 1)]
a later header without extra fields decodes as one with the defaults: True ; as one keeping the last ones: False
class 0, 4 envelopes: ffmpeg says ''
class 0, 8 envelopes: ffmpeg says 'Invalid bitstream, too many SBR envelopes in FIXFIX type SBR frame: 8'
class 3, 5 envelopes: ffmpeg says ''
class 3, 6 envelopes: ffmpeg says 'Invalid bitstream, too many SBR envelopes in VARVAR type SBR frame: 6'
class 3, 7 envelopes: ffmpeg says 'Invalid bitstream, too many SBR envelopes in VARVAR type SBR frame: 7'
class 0, one envelope under a 3 dB header reads in 1.5 dB steps
class 1, one envelope under a 3 dB header reads in 3 dB steps
class 2, one envelope under a 3 dB header reads in 3 dB steps
class 3, one envelope under a 3 dB header reads in 3 dB steps
type 14, 0 check bits: ffmpeg as type 13: False; AudioToolbox output: False
type 14, 8 check bits: ffmpeg as type 13: False; AudioToolbox output: False
type 14, 9 check bits: ffmpeg as type 13: False; AudioToolbox output: False
type 14, 10 check bits: ffmpeg as type 13: True; AudioToolbox output: False
type 14, 11 check bits: ffmpeg as type 13: False; AudioToolbox output: False
type 14, 12 check bits: ffmpeg as type 13: False; AudioToolbox output: False
extended data of 1 bytes: ffmpeg as without: True; AudioToolbox as without: True, as the core alone: False
extended data of 7 bytes: ffmpeg as without: True; AudioToolbox as without: True, as the core alone: False
extended data of 14 bytes: ffmpeg as without: True; AudioToolbox as without: True, as the core alone: False
extended data of 15 bytes: ffmpeg as without: True; AudioToolbox as without: True, as the core alone: False
extended data of 35 bytes: ffmpeg as without: True; AudioToolbox as without: True, as the core alone: False
one envelope's balances, 1.5 dB books: the same under both headers: True
noise floor balances, raw values ffmpeg takes: [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15]
noise floor balances across time: 25 codewords, Kraft sum 1.0, values -12 to 12
across frequency with BALANCE_3_FREQUENCY: frames decoding as across time: 3 of 3
across frequency with BALANCE_1_5_FREQUENCY: frames decoding as across time: 1 of 3
across frequency with NOISE_FREQUENCY: frames decoding as across time: 0 of 3
two envelopes, 1.5 dB header: codewords decoding unlike their values: 0 of 25
two envelopes, 3 dB header: codewords decoding unlike their values: 0 of 25
```
