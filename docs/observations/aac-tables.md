# AAC's tables, measured from two decoders

AAC's code books, scale factor bands, windows and temporal noise shaping (TNS) tables are
fixed by ISO/IEC 14496-3, a paid standard. This project uses free specifications only, so
`pieria-aac` holds them as measured here (`docs/decisions/mp3-and-aac-sources.md`).

The two decoders ran as black boxes:

- ffmpeg 9.0.2's own decoder (`-c:a aac`), which gives 32-bit floats;
- Apple's AudioToolbox decoder through the same ffmpeg (`-c:a aac_at`), which gives 16-bit
  samples, so its measurements carry 16-bit rounding.

`crates/pieria-aac/src/tables/measure.py` builds crafted frames, has both decoders decode them
and writes `books.rs`, `bands.rs` and `tools.rs` beside itself. It takes about two minutes and
writes the same files on every run. An entry is taken only where both decoders agree and every
measurement of it lands on the same value.

No ISO text, no transcription of it and no decoder's source was read. The model that wrote the
scripts had met descriptions of AAC in its training, and used them only to choose what to try.
Every value in the tables comes out of the measurements below.

The frames follow the layout in `aac-syntax.md`. `syntax.py`, beside `measure.py`, checks that
layout and the measured tables together on files from both encoders.

## Reading lines back out of decoded audio

A frame decoded between two silent frames gives 2048 samples. Each spectral line k (0 to 1023)
of a long frame decodes as a windowed cosine:

    y(n) = w(n) cos(2 pi / N (n + N/4 + 1/2) (k + 1/2)),   N = 2048

This is the form of an inverse MDCT, written from general signal-processing knowledge. Every
parameter in it was measured:

- **Long frames:** the size N, the phase N/4 + 1/2 and, for window shape 0, the sine window
  w(n) = sin(pi (n + 1/2) / N). Fitted to single-line frames, the form matches ffmpeg within
  1.4e-7 of full scale and AudioToolbox within its 16 bits.
- **Short windows:** the eight windows of a short frame decode the same way with N = 256, each
  starting 448 + 128j samples into the 2048.

So a line's value comes back as one dot product with its cosine, because the cosines of one
frame are orthogonal.

**The quantizer.** A quantized value q in a band with scale factor s decodes as a line of
sign(q) |q|^(4/3) 2^((s - 200) / 4). A short window's lines come out eight times larger. Single
lines at gains from 160 to 196 (184 in short windows) matched this within a relative 8e-4.
Higher gains would clip AudioToolbox's 16 bits. The 4/3 power held for every value up to
8191, through book 11's escapes, within a relative 3.3e-6.

## Spectral code books

Each book was found by searching its code tree. A probe is a mono frame whose first band (the
first two for the books whose codewords set four lines) uses the book. Its spectral bits are a
candidate prefix P, then ones. The decoder reads the codeword on the all-ones path below P, so
every probe parses and ends at an end element.

- If P is a codeword, P alone and P followed by a 0 give the same first values.
- If P is an inner node of the tree, the two read different codewords.

So P is taken as a codeword exactly when both decoders give equal first values, in both
surroundings. Books whose values carry separate sign bits are compared by magnitude, as the
added 0 then lands in a sign bit.

| Book | Codewords | Longest | Values a codeword sets | Range | Signs |
|---|---|---|---|---|---|
| 1, 2 | 81 each | 11, 9 bits | 4 | -1 to 1 | in the codeword |
| 3, 4 | 81 each | 16, 12 | 4 | 0 to 2 | one bit after the codeword per non-zero value, 1 for negative |
| 5, 6 | 81 each | 13, 11 | 2 | -4 to 4 | in the codeword |
| 7, 8 | 64 each | 12, 10 | 2 | 0 to 7 | as books 3 and 4 |
| 9, 10 | 169 each | 15, 12 | 2 | 0 to 12 | as books 3 and 4 |
| 11 | 289 | 12 | 2 | 0 to 16 | as books 3 and 4, with an escape for 16 |

Each book holds every combination of its values once. Its Kraft sum is exactly 1: every bit
string starts with exactly one codeword. The search would have stopped on anything else.

**Book 11's escape.** A 16 is followed, after the sign bits, by N ones, a zero and N + 4 bits,
and stands for 2^(N + 4) plus those bits. This was tried for N from 0 to 8, as the first and as
the second value of a pair. Both decoders refuse a run of nine ones.

The 33 codewords holding a 16 can't be found the all-ones way: an escape of ones never ends.
They were found below the nodes where probes failed. Each candidate is built with its sign
bits, an escape of 16 and then a known codeword. It is taken when it decodes as built with two
different known codewords after it.

**The second pass.** Every codeword was then decoded again by both decoders: shuffled, with
random signs, many to a frame, at another gain. All 1,240 came out as tabled, the furthest
within 0.009 of its value.

## The scale factor book

A probe is one band of book 1 holding (1, 0, 0, 0), with a candidate scale factor codeword.
When the candidate is a codeword, the frame decodes as built, and the line's level gives the
difference from the global gain. Otherwise the parse goes astray.

The tree was searched through ffmpeg's float output, which reaches every difference. Every
codeword was then decoded by both decoders, followed by a band of difference 0, at a gain that
puts it mid-range.

The book has 121 codewords, the differences -60 to 60, each once. The longest are 19 bits, the
shortest, 0, one bit. Every measurement landed within 0.0001 of its integer.

## Scale factor bands

A probe sets every line of one band to 1 or -1, with book 1's all-ones codeword, and nothing
below it. The band ends at the first line past it that isn't 1 or -1. Bands were probed one
after another until they filled the frame (1024 lines, or 128 in a short window). For long
windows, both decoders then refused a frame with one band more.

| Rates (Hz) | Long bands | Short bands |
|---|---|---|
| 96000, 88200 | 41 | 12 |
| 64000 | 47 | 12 |
| 48000, 44100 | 49 | 14 |
| 32000 | 51 | 14 |
| 24000, 22050 | 47 | 15 |
| 16000, 12000, 11025 | 43 | 15 |
| 8000, 7350 | 40 | 15 |

Each row is one table: rates in the same row gave the same edges. `bands.rs` holds the edges.
Every band is a multiple of four lines wide.

AudioToolbox refuses 7350 Hz streams, its own and ffmpeg's, before decoding a frame, so that
rate was measured with ffmpeg's decoder alone (`docs/decisions/aac-decoder.md`). Its bands, long
and short, came out the same as 8000 Hz's, and so did how far TNS reaches (below).

## Windows

A window was recovered from four frames, each with one of lines 0 to 3 set, by least squares
at each sample. All four cosines vanish together at two samples of the 2048, and these are left
out.

- **Shape 0** is the sine window, long and short: within 0.0009 for AudioToolbox, 1.4e-7 for
  ffmpeg.
- **Shape 1** is a Kaiser-Bessel-derived window: the square root of a normalized running sum of
  a Kaiser window, mirrored. A search over alpha in steps of 0.1, then 0.001, put both decoders
  at 4.0 for long windows and 6.0 for short ones, to within 0.003 for AudioToolbox. At those
  values ffmpeg matches within 1.3e-7.

Each window sequence was checked with every pair of shapes, in 88 checks, all within 0.0009:

- **Long (0):** the rising half takes the shape of the frame before, and the falling half the
  frame's own.
- **Start (1):** the rising half is long, as before. Then come 448 samples at 1, the falling
  half of a short window of the frame's shape, and 448 at 0.
- **Stop (3):** the mirror image of start. Its short rising half takes the shape of the frame
  before.
- **Eight short (2):** window 0's rising half takes the shape of the frame before, and every
  other half the frame's own.

## Temporal noise shaping

**Coefficients.** An impulse, a 1 on line 40, with an order-1 filter over it, spreads up the
lines as 1, -k, k^2 and so on. k is the coefficient the filter's index gives. Every index was
tried, at both resolutions, compressed or not.

| Index bits | Index i above 0 | Index i below 0 |
|---|---|---|
| 3 | sin(i pi / 7) | sin(i pi / 9) |
| 4 | sin(i pi / 15) | sin(i pi / 17) |

A compressed index is one bit shorter and sign-extended, and gives the same coefficient as the
same index uncompressed. Every measurement sat within 0.00125 of these forms. AudioToolbox's
16 bits decide that distance: ffmpeg's sit within 1e-6. Each line after the second scaled by
k again, within 0.00025.

**Higher orders.** A filter of order m takes its m coefficients as reflection coefficients,
turned into a predictor by the step-up recursion. Then each line becomes
y[n] = x[n] - a1 y[n-1] - ... - am y[n-m], up the lines, or down them with the direction bit
set. Random filters of every order from 1 to 12, both resolutions and directions, matched this
within 0.00024 of their peak, in 96 checks. The random indexes were kept to the inner half of
their range: near the ends, filters with gains of 40 and more differed between the two decoders
themselves by 1%. Both decoders refuse orders 13 and above in long windows. A short window's
order has three bits, so it stops at 7.

**Where a filter reaches.** A filter's length counts bands down from the window's band count,
not from max_sfb. Its lines stop at max_sfb, and at a band that depends on the rate. That band
was found by moving the impulse down from the top until a full-length filter spread it:

| Rates (Hz) | Long windows | Short windows |
|---|---|---|
| 96000, 88200 | below band 31 | below band 9 |
| 64000 | 34 | 10 |
| 48000 | 40 | 14 |
| 44100 | 42 | 14 |
| 32000 | 51 | 14 |
| 24000, 22050 | 46 | 14 |
| 16000, 12000, 11025 | 42 | 14 |
| 8000, 7350 | 39 | 14 |

## What measure.py printed

    book 1 81 codewords, longest 11 values -1 to 1
    ...
    book 11 289 codewords, longest 12 values 0 to 16
    scale factors 121 codewords, longest 19 worst 0.0001
    gain law worst relative error 7.95e-04
    escapes worst 3.29e-06 in 144 checks
    book 11 verified, worst 0.0091
    window ('kbd', 256) [(8.47e-08, 6.0), (0.000564, 6.002)]
    window ('kbd', 2048) [(1.24e-07, 4.0), (0.000699, 4.003)]
    sequences worst 8.59e-04 in 88 checks
    TNS divisors {(0, 1): 7, (0, -1): 9, (1, 1): 15, (1, -1): 17} worst 1.25e-03
    TNS orders worst 2.37e-04 in 96 checks, refused [13, 20, 31]
