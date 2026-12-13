# TrueHD decoding, faster, 2026-12-13

`pieria-truehd` decodes the six Dolby TrueHD streams it was checked on bit for bit with ffmpeg
(`docs/decisions/truehd.md`), but its speed against ffmpeg had been given only as one ratio.
Measured on both machines, main was already faster than ffmpeg on the desktop-class aarch64
machine, and on the low-power x86-64 one it was within a few percent either way: 1.02 and 1.11
times ffmpeg's wall time on two of the four streams timed there, which fails the speed rule
(`speed-and-memory.md`). This change makes the same samples in 0.84 to 0.94 times ffmpeg's wall
time there, and in about half main's time on aarch64.

## Where the time went

A profile of main decoding a 500 s stream on the aarch64 machine (`sample`, about 2,900
samples, with the hot functions kept apart so that each shows): applying the matrices took
38 %, predicting samples from the filters 14 %, the block loop 9 %, the residuals and their bit
reading 18 %, and the rest of the access unit (its framing, the segment CRC a byte at a time,
the block headers) 12 %. Each access unit also allocated: its presentation was cloned, with its
list of speakers, the restart headers were gathered into a vector, and the speakers were cloned
again for the output.

The x86-64 machine has no profiler, so there each part's share was estimated by running it
twice in one build: for a 58 s stream taking 870 ms, the second run of the residuals added
375 ms, of the predictions 300 ms, of the matrices about 260 ms.

## What changed

- **Matrices** are applied a matrix at a time over the whole block instead of a sample at a time
  over every matrix: a matrix's output at one sample reads the channels at that sample only, so
  the order between samples doesn't matter. Coefficients that are zero are skipped, as real
  streams leave out about half of them (the 7.1 beds observed have 8 matrices of 1 to 7
  coefficients over 8 channels), and the rest run down a channel's samples in a loop the
  compiler vectorizes. The dither values are drawn for the block first, in the same order.
- **Bit reading**: the reader keeps its next bits in a 64-bit word, topped up eight bytes at a
  time, instead of loading eight bytes at the position for every read.
- **Prediction**: each channel's filters are set up once a block rather than looked up for every
  sample, and the history moves on by writing its arrays whole rather than shifting them in
  place.
- **Bypassed bits**: a block whose matrices have none clears them once instead of reading an
  empty mask for every sample.
- **Segment CRC**: eight bytes at a time with eight tables (the CRC's step is linear, so the
  bytes' parts add up), and the parity a word at a time.
- **No allocation per access unit**: the presentation and the restart headers are borrowed and
  kept in an array, the output's speakers are copied only when they change, and a major sync
  like the last one doesn't make its presentation again.
- **Output**: shifting and checking the samples' range runs through a block without stopping at
  each sample, and the timing program interleaves its output a sample at a time.

Tried and dropped:

- Every prediction as a sum of all eight coefficients, zero past the filter's order: as fast on
  aarch64, 6 % to 17 % slower on x86-64, where the compiler vectorized the sums without a signed 64-bit
  multiply.
- Reading every residual of a block first, then predicting a channel at a time: 53 % slower on
  aarch64. A channel's prediction is a chain where each sample waits for the one before, and
  decoding the channels side by side is what hides that wait.
- A buffer per channel holding the history and the block's samples in a row; topping up the bit
  reader without asking whether it needs it; a lookup table for "no codebook" so that a residual
  takes no branch on its book; extracting the bits after a Huffman code without a branch: none
  measured a gain.
- Building for x86-64-v2 (SSE4.1): 2 % faster than the plain x86-64 build, too little for vector
  code by hand (`simd.md`).

No threads (`threads.md`). An access unit is 3 µs of work on aarch64 and 12 µs on x86-64, too
little to hand to another thread one at a time, and a unit's substreams feed one set of matrices,
so splitting them would need units batched and their channels held for each, behind a new
interface. The speed rule is met without them.

## Method

The six Dolby streams of `docs/decisions/truehd.md`, extracted as raw TrueHD: one 7.1 (C) and
five with Dolby Atmos and a 7.1 bed, 2,484,359 access units in all:

| Stream | Kind | Length |
|---|---|---|
| A | Atmos | 58.0 s |
| B | Atmos | 63.5 s |
| C | 7.1 | 94.5 s |
| D | Atmos | 500.4 s |
| E | Atmos | 737.0 s |
| F | Atmos | 616.8 s |

The crate's `decode` example decoded each to interleaved 24-bit samples on standard output, sent
to `/dev/null`; "before" is main (`b596eed`), "after" this change, both release builds (on
x86-64 static `x86_64-unknown-linux-musl`). ffmpeg ran as
`ffmpeg -v error -nostdin -i IN -f s24le -`, writing the same samples in its own channel order.
The three commands took turns, 5 runs each: the median wall time, the median processor time in
brackets, and the largest peak memory.

- Desktop-class aarch64, 16 cores, ffmpeg 9.0.2, all six streams. Other work on the machine kept
  its 1-minute load average between 7 and 48 during the runs, so its numbers carry more spread
  than usual, ffmpeg's most, as it runs on several threads.
- Low-power x86-64, 4 cores, ffmpeg 9.1, streams A to D, its load average 0.2 before the runs.

## Results

Desktop-class aarch64:

| Stream | Pieria before | Pieria after | ffmpeg |
|---|---|---|---|
| A | 457 ms (452 ms), 2.6 MiB | 248 ms (244 ms), 2.6 MiB | 1,367 ms (2,609 ms), 14.9 MiB |
| B | 545 ms (544 ms), 2.6 MiB | 296 ms (293 ms), 2.6 MiB | 1,460 ms (2,903 ms), 15.0 MiB |
| C | 644 ms (642 ms), 2.6 MiB | 429 ms (427 ms), 2.6 MiB | 2,309 ms (3,536 ms), 14.8 MiB |
| D | 3,598 ms (3,596 ms), 2.6 MiB | 1,843 ms (1,841 ms), 2.6 MiB | 6,096 ms (17,263 ms), 15.2 MiB |
| E | 5,315 ms (5,314 ms), 2.6 MiB | 2,684 ms (2,682 ms), 2.6 MiB | 8,893 ms (25,092 ms), 15.3 MiB |
| F | 4,268 ms (4,266 ms), 2.6 MiB | 2,220 ms (2,219 ms), 2.6 MiB | 7,323 ms (20,804 ms), 15.0 MiB |

Low-power x86-64:

| Stream | Pieria before | Pieria after | ffmpeg |
|---|---|---|---|
| A | 1,009 ms (990 ms), 1.5 MiB | 870 ms (860 ms), 1.5 MiB | 1,036 ms (2,440 ms), 55.6 MiB |
| B | 1,161 ms (1,140 ms), 1.5 MiB | 955 ms (940 ms), 1.5 MiB | 1,134 ms (2,680 ms), 55.8 MiB |
| C | 1,615 ms (1,600 ms), 1.5 MiB | 1,452 ms (1,440 ms), 1.5 MiB | 1,624 ms (3,930 ms), 55.8 MiB |
| D | 8,600 ms (8,580 ms), 1.5 MiB | 7,295 ms (7,270 ms), 1.5 MiB | 7,777 ms (20,000 ms), 55.8 MiB |

On x86-64 Pieria now takes 0.84, 0.84, 0.89 and 0.94 times ffmpeg's wall time, against 0.97,
1.02, 0.99 and 1.11 before, with 37 % of its processor time or less and 1.5 MiB of memory
against 56 MiB. On aarch64 it takes 0.18 to 0.30 times ffmpeg's wall time, against 0.28 to 0.60
before, and 2.6 MiB against 15 MiB. The speed rule is met on both machines for every stream.

## Same samples

Every sample equals main's: the six streams (2,484,359 access units, 99,374,330 samples per
channel, no unit skipped) on aarch64, streams A to D on x86-64, and the crate's test files. On
damaged input the two decoders were compared unit by unit, every result and error alike:
1.4 million access units of the real streams with bits flipped inside their substream segments
and the segments' parity and CRC made right again, so that the damage reaches the block headers,
filters and matrices (from "a sample outside 24 bits" to "a restart header after a segment's
first block", and units that decode to wrong samples until the lossless check fails);
9.2 million units cut from random bytes, raw and wrapped to pass every check as the fuzz target
does; and the 34,882 units of the 710 inputs in the `truehd` fuzz target's corpus after
10 minutes of fuzzing.
