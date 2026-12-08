# AAC's frames, as observed

How an AAC LC frame lays out its audio, learned the way `aac-setup-data.md` learned the setup
data: from files independent encoders make, run as black boxes, and from crafted frames. The
standard that defines it, ISO/IEC 14496-3, is paid, and wasn't read, nor any transcription of
it or any decoder's source. The model that wrote this had met descriptions of the layout in its
training, and used them only to choose what to check.

## How it was confirmed

`crates/pieria-aac/src/tables/syntax.py` reads frames with the layout below and the tables
`measure.py` measured (`aac-tables.md`). It makes ADTS files with ffmpeg 9.0.2's encoder
(`-c:a aac`) and Apple's AudioToolbox encoder through ffmpeg (`-c:a aac_at`):

- sources: a sine, white noise, a chirp, and clicks over a quiet tone;
- every rate from 8000 to 96000 Hz;
- mono, stereo and 5.1;
- 32, 96 and 256 kbit/s.

Every frame of the 756 files the encoders made, 10,476 from ffmpeg's and 5,724 from Apple's,
reads to its end element and stops within the byte its ADTS length gives. AudioToolbox refused
108 of the combinations, at high rates with low bit rates and the like. One wrong field width,
code book entry or band edge would send a frame astray.

The crafted frames `measure.py` builds use the same layout, and decode as built in both
decoders. Parts the encoders never wrote were checked that way:

- book 11's escapes beyond what the encoders needed;
- 3-bit TNS coefficients;
- every TNS order up to 12, and its limit;
- data stream elements, and the order of lines in grouped short windows, which `syntax.py`
  checks with crafted frames before reading the encoders' files.

## The raw data block

A frame (an ADTS frame's payload, an MP4 sample, a Matroska block) is a run of elements, each
a 3-bit type then a 4-bit tag, until the end element:

| Type | Element | Seen |
|---|---|---|
| 0 | single channel (SCE) | mono, 5.1's centre |
| 1 | channel pair (CPE) | stereo, 5.1's two pairs |
| 3 | low-frequency channel (LFE) | 5.1; laid out as an SCE |
| 4 | data stream (DSE) | not written by either encoder; see below |
| 6 | fill (FIL) | ffmpeg's first frame holds its version; AudioToolbox pads with it |
| 7 | end, with no tag | closing every frame, then zero bits to the byte |

Types 2 and 5 weren't written by either encoder into these files. Type 5, a program
configuration, is what ffmpeg's encoder writes first in the first frame of an ADTS stream
without a channel configuration (`aac-program-config.md`).

**Fill.** The tag field is a count of bytes. A count of 15 is followed by 8 more bits, and the
count is then 15 plus those, less 1. The bytes follow.

**Data stream.** The tag, then a 1-bit align flag, then an 8-bit count. A count of 255 adds a
second 8-bit count. With the flag set the reader moves to the next byte boundary of the frame.
The bytes follow. Crafted frames holding 0, 3 and 300 bytes, aligned and not, before or after
the audio, decode the same as without them in both decoders.

## A channel (SCE, LFE, and each half of a CPE)

In order:

1. **global_gain**, 8 bits.
2. **ics_info**, unless a CPE shares it (below):
   - 1 bit, always 0;
   - window_sequence, 2 bits: 0 long, 1 start, 2 eight short, 3 stop;
   - window_shape, 1 bit: 0 sine, 1 Kaiser-Bessel-derived (`aac-tables.md`).
   - For a short sequence, max_sfb in 4 bits, then 7 grouping bits. Bit i set puts window
     i + 1 in the same group as window i, so the bits make from one to eight groups.
   - For the others, max_sfb in 6 bits, then a predictor flag, always 0. A frame with it set is
     another profile's.

   max_sfb is the number of bands coded. A frame whose max_sfb is past the rate's band count
   (`aac-tables.md`) is refused by both decoders.
3. **Sections**, for each group: until max_sfb bands are covered, a 4-bit code book, then a
   length. The length is a 5-bit field (3-bit in short windows). Its largest value, 31 (7),
   adds itself, and another field follows. Book 0 bands hold nothing. Books 13, 14 and 15 are
   noise and intensity bands (`aac-decoding.md` says what they do). Book 12 was never seen.
4. **Scale factors**, for each group and band in order:
   - nothing for book 0;
   - for the first noise band, 9 bits;
   - for every other band but book 0, a codeword of the scale factor book.
5. **Pulse data**: a flag. When set: 2 bits (pulses less one), a 6-bit band, and for each pulse
   a 5-bit offset and 4-bit amplitude. Neither encoder wrote it; crafted frames confirm the
   layout in both decoders (`aac-decoding.md`, "Pulses").
6. **TNS data**: a flag. When set, for each window (one, or eight in a short frame):
   - a filter count, 2 bits (1 bit in short windows);
   - if any filter, 1 bit of coefficient resolution, 3- or 4-bit indexes.
   - Then for each filter: its length in bands, 6 bits (4); its order, 5 bits (3); and, if the
     order isn't 0, a direction bit, a compress bit and the order's indexes. Each index is one
     bit shorter when compressed.
7. **Gain control**: a flag, always 0. It belongs to another profile.
8. **Spectral data**, for each group, for each band not of books 0 or 13 to 15. In that band,
   for each window of the group in turn, the band's lines are coded in order:
   - by codewords of four values (books 1 to 4) or two (books 5 to 11);
   - after each codeword of an unsigned book, a sign bit for each non-zero value;
   - then book 11's escapes.

   Crafted frames confirm the order within a group: four grouped windows over two bands, with a
   different codeword in each place, decoded in both decoders with band 0 of windows 0 to 3
   first, then band 1 of each.

## A channel pair

After the tag, a 1-bit common window flag:

- **0:** two channels follow, each with its own ics_info.
- **1:** one ics_info follows, shared by both, then a 2-bit M/S mask field. A value of 1 is
  followed by one bit for each group and band up to max_sfb. Values 0 and 2 have no bits, and
  3 was never seen. The two channels then follow, without ics_info.

Both encoders wrote all three seen mask values. ffmpeg's also wrote pairs without a common
window.

## What each encoder used

From `syntax.py`'s counts:

- **Both:** every spectral book 1 to 11, intensity bands of book 15, M/S, TNS, and all four
  window sequences in both shapes.
- **ffmpeg's alone:** noise bands (book 13).
- **Neither:** book 14, pulse data, 3-bit TNS coefficients, coupling channels, or a program
  configuration inside a frame.
