# What AAC's tools do to the audio, as observed

`aac-tables.md` measured AAC's tables, and `aac-syntax.md` recorded the layout of its frames.
This file records what the tools in a frame do to the decoded audio. It was observed the same
way: crafted frames decoded by ffmpeg 9.0.2's decoder (`-c:a aac`) and Apple's AudioToolbox
(`-c:a aac_at`), both run as black boxes. No ISO text, transcription or decoder source was
read.

`crates/pieria-aac/src/tables/observe.py` builds the frames and prints what each decoder gave.
Values below are line values over a quantized 1 at the frame's gain, read back as
`aac-tables.md` describes. Where the decoders differ, this file says so, and
`docs/decisions/aac-decoder.md` says which way Pieria goes.

## Three running values

A channel's bands carry three values, each running from its own start through the bands that
use it:

- **Scale factors** start from the global gain. Each band of books 1 to 11 adds its codeword's
  difference.
- **Intensity positions** start from 0. Each band of books 14 and 15 adds its codeword's
  difference.
- **Noise energies.** The first band of book 13 reads 9 bits and starts at the global gain plus
  those bits less 256. Each later one adds its codeword's difference.

A channel mixing all three, in the order normal, intensity, noise, normal, intensity, noise,
gave every band the value this predicts, in both decoders.

**Range.** Scale factors from 0 to 255 decode. ffmpeg refuses a frame whose scale factor runs to
256 or to -1; AudioToolbox decodes it.

## Mid/side

A channel pair with a common window and an M/S mask of 1 flags each band; a mask of 2 flags
them all. In a flagged band, the two channels' lines are M and S, and decode as left = M + S and
right = M - S, unscaled. Both decoders agree on all of this, and on the following:

- A flagged band where either channel is a noise band isn't changed.
- A flagged band where the left channel has book 0 decodes as left = S and right = -S.

## Intensity

A right-channel band of book 15 or 14 takes the left channel's lines times 2^(-position / 4).
Book 15 keeps their sign, and book 14 negates them. With an M/S mask of 1, a flagged band
negates them again. This held for positions -4 to 4 in both decoders, and a left band of book 0
gives silence.

With a mask of 2, the decoders differ:

- ffmpeg negates intensity bands, as if every band were flagged;
- AudioToolbox doesn't.

Neither encoder wrote intensity under a mask of 2. In `syntax.py`'s files, ffmpeg's encoder
wrote it under masks 0 and 1 only (435 and 1,597 pairs), and so did Apple's (431 and 401).

## Noise bands

A noise band's lines are random, scaled so that the squares of its lines sum to
2^((n - 190) / 2), where n is the band's noise energy.

- **Long windows:** this held, exactly, for bands of 4 to 96 lines and energies from -25 to -3
  in log2, in both decoders. The width doesn't matter.
- **Short windows:** each window of a band gets that energy times 64, the square of a short
  window's factor of 8. Each window of a group is scaled on its own: three grouped windows came
  out at the same energy each.
- **Noise in both channels of a pair:** the decoders differ. ffmpeg's two noises are
  independent, with a correlation of 0.04 between them, whether or not the band is flagged
  M/S. AudioToolbox gives the same noise to both channels, a correlation of 1, flagged or not.

## Pulses

Pulse data adds to quantized values before the |q|^(4/3) law:

- The first pulse is its offset past the start of its band. Each further pulse is its offset
  past the one before, and two pulses at one line both count.
- A pulse moves a value away from zero by its amplitude: 3 with 1 gives 4, and -2 with 2 gives
  -4. A zero goes negative: 0 with 3 gives -3.

Both decoders agree, with pulses at four lines and offsets up to 31, in band 3 and band 5.

## The order of the tools

TNS runs on each output channel after mid/side and intensity:

- With M/S on and a filter on the first channel, the left output (M + S) is filtered and the
  right one (M - S) isn't.
- An intensity band takes the left channel's lines from before its filter.
- A filter on the right channel filters the intensity band's lines.

Both decoders agree.

## Channel configurations

A configuration fixes the elements a frame holds, in order: S a single channel, C a channel
pair, L a low-frequency channel. The table gives the coded channel each output channel carries,
counting a pair as two and starting from 0.

| Configuration | Elements | ffmpeg's layout | ffmpeg's output | AudioToolbox's output |
|---|---|---|---|---|
| 1 | S | mono | 0 | 0 |
| 2 | C | stereo | 0 1 | 0 1 |
| 3 | S C | 3.0 | 1 2 0 | 1 2 0 |
| 4 | S C S | 4.0 (back centre) | 1 2 0 3 | nothing decoded |
| 5 | S C C | 5.0 | 1 2 0 3 4 | 1 2 0 3 4 |
| 6 | S C C L | 5.1 | 1 2 0 5 3 4 | 1 2 0 5 3 4 |
| 7 | S C C C L | 7.1 | 1 2 0 7 5 6 3 4 | 0 1 2 3 4 5 6 7 |
| 11 | S C C S L | 6.1 (back) | 1 2 0 6 3 4 5 | 0 1 2 3 4 5 6, as 6.1 |
| 12 | S C C C L | 7.1 | 1 2 0 7 5 6 3 4 | 1 2 0 7 5 6 3 4 |

So the single channel of configurations 3 to 7 is the centre, and the first pair is the front
left and right. ffmpeg calls the second pair of configurations 5 and 6 the back pair. It calls
configuration 7's second pair the side pair and its third the back pair. AudioToolbox calls the
pair of 5 and 6 the side pair. For configuration 7 it gives the channels in coded order under a
7.1 label.

Configurations 11 and 12 fit in no ADTS header, whose field has 3 bits, so they were decoded
from Matroska, whose config carries them. ffmpeg calls 11's second pair the back pair and its
last single the back centre; it lays 12 out as 7, under the same name. Apple's encoder writes
11 for 6.1 and ffmpeg's writes 12 for 7.1, in MP4 and Matroska. ffmpeg's ADTS writer refused
7.1, as a configuration above 7. Neither decoder decoded 8, 9 or 10 with 7's elements (ffmpeg calls them
invalid). ffmpeg decoded 13 with them as 22.2, which wasn't looked at further.

The element orders agree with what both encoders wrote (`aac-syntax.md`). Each encoder also
chose configuration 4 for a 4.0 input. AudioToolbox doesn't decode configuration 4 at all, its
own encodes included.
