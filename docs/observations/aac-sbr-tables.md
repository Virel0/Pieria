# SBR's code books, measured from two decoders

HE-AAC's SBR codes its envelopes, their balance between a coupled pair's channels, and its
noise floors with Huffman code books fixed by ISO/IEC 14496-3, a paid standard. This project uses free specifications only, so `pieria-aac` holds them as measured
here (`docs/decisions/mp3-and-aac-sources.md`), with the frames and decoders `aac-sbr.md`
describes: ffmpeg 9.0.2's decoder (`-c:a aac`) and Apple's AudioToolbox through `afconvert`,
both giving 32-bit floats.

`crates/pieria-aac/src/tables/sbr_measure.py` builds crafted frames, has both decoders decode
them, and writes `sbr_books.rs` beside itself. It writes the same file on every run. A codeword
is taken only where both decoders land the ruler (below) and read the same whole number of
steps.

No ISO text, no transcription of it and no decoder's source was read. The model that wrote the
scripts had met descriptions of SBR in its training, and used them only to choose what to try.
Every codeword and value in the tables comes out of the measurements below.

## The books

| Book | Used for | Codewords | Longest | Values |
|---|---|---|---|---|
| `ENVELOPE_1_5_FREQUENCY` | 1.5 dB steps, across frequency | 121 | 20 | -60 to 60 |
| `ENVELOPE_1_5_TIME` | 1.5 dB steps, across time | 121 | 19 | -60 to 60 |
| `ENVELOPE_3_FREQUENCY` | 3 dB steps, across frequency | 63 | 20 | -31 to 31 |
| `ENVELOPE_3_TIME` | 3 dB steps, across time | 63 | 19 | -31 to 31 |
| `BALANCE_1_5_FREQUENCY` | balances in 1.5 dB steps, across frequency | 49 | 19 | -24 to 24 |
| `BALANCE_1_5_TIME` | the same, across time | 49 | 17 | -24 to 24 |
| `BALANCE_3_FREQUENCY` | balances in 3 dB steps, across frequency | 25 | 14 | -12 to 12 |
| `BALANCE_3_TIME` | the same, across time | 25 | 14 | -12 to 12 |
| `NOISE_FREQUENCY` | noise floors, across frequency | 61 and 2 unread | 20 | -30 to 30 |
| `NOISE_TIME` | noise floors, across time | 61 and 2 unread | 14 | -30 to 30 |

Each book holds each value once, and its Kraft sum is exactly 1, the noise books' with their
unread codewords (below): every bit string starts with exactly one codeword.

## The all-zeros codeword

Probes fill the bands they don't test with the codeword a run of zeros reads as. A run of j
zeros per band was tried for j from 1 up. The right j is the one after which a raw value
written next lands where it was written: moving that raw value by some steps moves its
envelope by exactly as many, in both decoders. For 3 dB steps it is `0`, across frequency and across time;
for 1.5 dB steps `00`, both ways. Over four frames of envelopes coded with it alone, the last
band's total sat within 0.05 of a step per band of the first's: its value is 0.

## Searching a tree

A probe is a mono frame at a 24000 Hz core with start 8 and stop 8, so six bands at low
resolution, and limiter gains 3, so each band keeps its own level (`aac-sbr.md`).

- **Across frequency:** two envelopes. The first holds the candidate prefix P in its last band,
  after all-zeros codewords. The second starts with a raw value, the ruler, chosen so that read
  one to seven bits late it comes out at least two steps away.
- **Across time:** four envelopes. The first is flat across frequency, the second holds P in its
  last band across time, the third repeats it, and the fourth starts with the ruler.

Each probe is decoded beside a calibration frame, the same frame with the all-zeros codeword in
P's place. When P is a codeword, the ruler's envelope comes out as in the calibration frame,
within a step, in both decoders, and P's band differs from the calibration's by its value. When
P is only part of a codeword, the decoder reads on into the ruler, and that envelope moves by
tens of decibels. P is the last code before the ruler, so a decoder that read on past it can't
find its way back first. Each prefix is tried with the other bands at a middle value, at 0 and
at the top of the range, so its band is in range at one of them at least. A prefix whose ruler
lands at none is split in two.

Across time, the value is read from a second frame whose fourth envelope is flat rather than the
ruler, so a ruler loud enough to show beside a loud probed band can't spill into the reading of
a quiet one.

**Values out of reach.** Both decoders decode band values from 0 to about 34 steps of 3 dB in
these frames (`aac-sbr.md`, "Envelope values"), and AudioToolbox shows a band only down to about
60 dB below its neighbours. So a codeword whose ruler lands but whose value the two decoders
don't read alike is read again in a chain: the codeword, then known codewords summing to minus
the guessed value, so the last band comes back near the others. A chain is taken when both
decoders read a whole step within 3 of the guess. The guesses are ffmpeg's reading alone, then
every value not yet found. Across time, where the deep band spreads into the next envelope,
each chain is read against the same chain of the known codeword nearest the guess, whose deep
band spreads alike, and the spread cancels.

## Balance books

The second channel of a coupled pair codes each band's balance (`aac-sbr.md`, "A coupled
channel pair"), and each step moves the left channel over the right by 6.02 dB in 3 dB steps
and 3.01 dB in 1.5 dB steps. Both channels' cores are the same, so the left over right ratio in
a band reads its balance exactly. The probes are the envelope probes above, with the balance
envelopes in the second channel and the ratio read where the level was; the all-zeros codeword
is `0` in all four books, the band ratios coming out equal along it. Balances run from 0 to 12
in 3 dB steps and 0 to 24 in 1.5 dB steps here, so every codeword lands at one of the three
bases.

## Noise floor books

A noise floor doesn't show in a band's level, which the envelope fixes. It shows in a band
holding a sinusoid: the sinusoid stands above the rest of its band by 3.01 dB more for each step
the floor rises, from 11 to 30 (`aac-sbr.md`). So noise probes are frames of one envelope and
one noise floor of four bands, flagging two sinusoids: one in the top band, inside the last
noise band, which holds the probed code; and one in band 0, inside noise band 0, whose value is
the raw one. The flags come right after the floor, so they are the ruler: a decoder that read
past the probed prefix reads them late, and band 0's sinusoid lands elsewhere or nowhere. A
probe lands when that sinusoid stands 6 dB clear where its flag put it, in both decoders.

- **Across frequency:** every frame's floor holds the codes after the raw value, so four
  frames of the same floor are read at once.
- **Across time:** the first frame's floor is flat; the second's holds the codes across time;
  the following frames repeat it with the all-zeros codeword, `0` both ways.

A floor value under 11 can't be read, so a reading that puts the probed band there counts as
unread, and the value comes from a chain. A code taking the band above 30 from a base of 11
lands on a lifted floor: noise band 0 at 16, then two codes of -8 take bands 1 and 2 to 0, so
band 3 can take any value from 0 to 30 while band 0's sinusoid still shows.

**Unread codewords.** ffmpeg refuses a noise floor of 31 ("noise_facs_q 31 is invalid") and
below 0; AudioToolbox decodes 31. Each noise book has two leaves no probe lands at any base:
every value from -30 to 30 is already another codeword's, so theirs lie outside, and any frame
using one takes a floor out of the 0 to 30 ffmpeg decodes. They are tabled as unread, so a
decoder can refuse them as ffmpeg does.

**Envelope books.** The noise floor book across frequency gives every codeword the same value
as `ENVELOPE_3_FREQUENCY` does, and its two unread leaves are that book's codewords for -31 and
31. The noise floor book across time is a tree of its own, sharing 8 codewords with
`ENVELOPE_3_TIME`.

## What sbr_measure.py printed

It took about 25 minutes, and a second run wrote the same file.

    steps 0 f all-zeros codeword 00 value per band {'aac': 0.005, 'at': 0.008}
    level 0 f 121 codewords, 22 read in chains
    ENVELOPE_1_5_FREQUENCY 121 codewords, longest 20 values -60 to 60
    steps 0 t all-zeros codeword 00 value per band {'aac': 0.023, 'at': 0.042}
    level 0 t 121 codewords, 54 read in chains
    ENVELOPE_1_5_TIME 121 codewords, longest 19 values -60 to 60
    steps 1 f all-zeros codeword 0 value per band {'aac': 0.002, 'at': 0.004}
    level 1 f 63 codewords, 14 read in chains
    ENVELOPE_3_FREQUENCY 63 codewords, longest 20 values -31 to 31
    steps 1 t all-zeros codeword 0 value per band {'aac': 0.012, 'at': 0.021}
    level 1 t 63 codewords, 27 read in chains
    ENVELOPE_3_TIME 63 codewords, longest 19 values -31 to 31
    balance 0 f 49 codewords, 0 read in chains
    BALANCE_1_5_FREQUENCY 49 codewords, longest 19 values -24 to 24
    balance 0 t 49 codewords, 8 read in chains
    BALANCE_1_5_TIME 49 codewords, longest 17 values -24 to 24
    balance 1 f 25 codewords, 0 read in chains
    BALANCE_3_FREQUENCY 25 codewords, longest 14 values -12 to 12
    balance 1 t 25 codewords, 3 read in chains
    BALANCE_3_TIME 25 codewords, longest 14 values -12 to 12
    noise f codewords landing in no frame both decoders take: ['11111111111111110000', '11111111111111111111']
    noise 1 f 61 codewords, 11 read in chains
    NOISE_FREQUENCY 61 codewords, longest 20 values -30 to 30
    noise t codewords landing in no frame both decoders take: ['1111111001110', '11111111111111']
    noise 1 t 61 codewords, 11 read in chains
    NOISE_TIME 61 codewords, longest 14 values -30 to 30
    noise bands 0 gives 1 noise floor bands
    noise bands 1 gives 1 noise floor bands
    noise bands 2 gives 3 noise floor bands
    noise bands 3 gives 4 noise floor bands
    resolution 0 6 bands, edges [16, 18, 20, 24, 28, 32, 41]
    resolution 1 12 bands, edges [16, 17, 18, 19, 20, 22, 24, 26, 28, 30, 32, 36, 41]
    limiter fields (2, 0, 1, 1) read -4 as {'aac': -2.66, 'at': -2.61}
    limiter fields (2, 1, 1, 1) read -4 as {'aac': -2.64, 'at': -2.64}
    limiter fields (2, 2, 1, 1) read -4 as {'aac': -3.23, 'at': -3.23}
    limiter fields None read -4 as {'aac': -3.23, 'at': -3.23}
    limiter fields (2, 3, 1, 1) read -4 as {'aac': -4.0, 'at': -4.0}
