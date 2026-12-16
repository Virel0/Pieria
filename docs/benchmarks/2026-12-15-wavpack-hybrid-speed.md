# WavPack decoding, faster: hybrid lossy and lossless, 2026-12-15

Hybrid decoding (`docs/decisions/wavpack-hybrid.md`) missed the speed rule
(`speed-and-memory.md`) on the desktop-class aarch64 machine: 643 ms against ffmpeg's 597 ms
on one thread and 160 ms against 132 ms at both tools' defaults, as measured when it was added.
This change makes the same samples in 0.58 of main's time there and 0.83 of it on the
low-power x86-64 machine, and meets the rule for hybrid lossy decoding on both machines.

## Where the time went

A profile of main (`ba4fce39`) decoding 25 minutes of hybrid `-c4` stereo on one thread on
aarch64 (Instruments' time profiler, 3,377 samples): the decorrelation passes took 45 %, the
hybrid entropy coder 42 % (its count of ones, called out of line, 4 % of that), the `decode`
example's output 5 %, the rest of the block (mid/side, the checksum, the clamping) 3.5 %, and
copying a block's channels apart 2 %.

The passes ran one pass and one channel at a time. Each pass's samples form a chain: a
sample's prediction needs the sample before, through a 64-bit multiply, so a pass over one
channel waits several cycles a sample whatever else is free. `wavpack`'s default mode
writes five passes (terms 18, 18, 2, 17 and 3), so a stereo block went through ten such chains
one after another. The entropy coder looked up each residual's channel by index and its
medians through it, and called its count of ones out of line.

## What changed

- **Passes together.** In stereo, up to five consecutive passes of a channel's own terms run
  through the block together, a frame at a time, both channels side by side, so up to ten
  chains are in flight at once. Longer runs split as evenly as they go (16 passes as 4, 4, 4
  and 4); a cross-channel pass (terms -1 to -3) runs alone between them, as before. Each mix of
  history types is a loop of its own, compiled from generic stages; terms 17 and 18 share one
  type, told apart by a mask and a shift, so that five passes make 62 loops rather than 363.
  Mono blocks run their passes one at a time, as before.
- **The coder a frame at a time.** Hybrid and lossless blocks read a frame's two residuals in
  turn with the channel fixed, so each channel's medians and limits sit at known places, and
  the count of ones is inlined. A block with its correction keeps its own loop.
- **The slow level's logarithm** finds the top 9 bits with one shift pair instead of a branch
  on the magnitude's length, and without a branch for 0, which the same arithmetic gives.
- **The block checksum** takes four samples a step (`81·crc + 27·a + 9·b + 3·c + d`, the same
  sum modulo 2^32), so its chain is one multiply and add per four samples.
- **Copying a stereo block's channels apart** takes one pass over its frames.

Tried and dropped, each timed on one thread on aarch64 against the step before it:

- All five passes in one loop with their terms chosen at run time: 26 % slower than groups
  of three and two chosen so (registers spilled, a branch on the term every step). Three
  history types (17, 18, the rest) instead of two: 2 % faster, but 363 loops and 330 KB more
  code than the 62 loops of two types.
- On x86-64, groups of three and two with their terms chosen at run time were 3 % faster than
  the typed groups of five kept here; on aarch64 the typed ones were 3 % (groups of three) and
  10 % (five) faster. One version is kept: the typed one, still 17 % faster than main on
  x86-64.
- Without branches: the ranges chosen by the count of ones (3 % slower), the coder's held-over
  zero and parity (2 % slower), the second reading of a code (no change), the bit reader
  topping up eight bytes on every read (18 % slower).
- Reading the hybrid halving's bits from one look at the next 32, a weight update without its
  multiply, the coder's state copied into locals for the loop, the limits' update inlined:
  no measurable change, so left out.

No SIMD, no `unsafe`, no new dependencies.

## Method

5 minutes of 44.1 kHz 16-bit stereo, `cd.wav` of `2026-12-07-matrix.md` (the tones and pink
noise of `2026-12-05-flac-decode.md`), encoded three ways, none committed:

```sh
wavpack -q cd.wav -o lossless.wv          # wavpack's own encoder, default mode
wavpack -q -c4 cd.wav -o hybrid.wv        # hybrid, 4 bits a sample, with hybrid.wvc
ffmpeg -i cd.wav -c:a wavpack ffwv.wv     # ffmpeg's encoder
```

The crate's `decode` example wrote each to standard output, sent to `/dev/null`: "main" at
`ba4fce39`, "new" this change, release builds (on x86-64 static `x86_64-unknown-linux-musl`).
ffmpeg ran as `ffmpeg -v error -nostdin -i IN -f s32le -`, with `-threads 1` before `-i` for one
thread; `wvunpack -q -y -r hybrid.wv -o -` decoded with the correction file. The commands took
turns, a first run not counted, then the median wall time, the median processor time in
brackets, and the largest peak memory: 9 runs each on aarch64, 6 on x86-64 (there through GNU
time, whose clock counts 10 ms steps).

- Desktop-class aarch64, 16 cores, ffmpeg 9.0.2. Other work kept its 1-minute load average
  between 7 and 12 during the runs, so ffmpeg's times, on many threads, vary most.
- Low-power x86-64, 4 cores, ffmpeg 9.1, load average 0.1 before the runs.

## Results

Desktop-class aarch64:

| | Main | New | ffmpeg (`wvunpack` with `.wvc`) |
|---|---|---|---|
| Hybrid lossy, 1 thread | 636 ms (634 ms), 3.0 MiB | 371 ms (369 ms), 3.1 MiB | 634 ms (699 ms), 16.6 MiB |
| Hybrid lossy, defaults | 164 ms (674 ms), 8.0 MiB | 94 ms (395 ms), 8.5 MiB | 112 ms (776 ms), 19.8 MiB |
| Hybrid with `.wvc`, defaults | 224 ms (919 ms), 10.9 MiB | 187 ms (772 ms), 10.8 MiB | 235 ms (868 ms), 6.2 MiB |
| Lossless (`wavpack`), 1 thread | 601 ms (600 ms), 2.9 MiB | 334 ms (332 ms), 2.9 MiB | 517 ms (556 ms), 15.4 MiB |
| Lossless (`wavpack`), defaults | 154 ms (627 ms), 12.0 MiB | 85 ms (353 ms), 11.0 MiB | 73 ms (635 ms), 19.6 MiB |
| Lossless (ffmpeg), 1 thread | 445 ms (442 ms), 2.7 MiB | 314 ms (313 ms), 2.8 MiB | 469 ms (545 ms), 15.1 MiB |
| Lossless (ffmpeg), defaults | 111 ms (466 ms), 5.3 MiB | 78 ms (334 ms), 6.4 MiB | 81 ms (617 ms), 18.0 MiB |

Low-power x86-64:

| | Main | New | ffmpeg |
|---|---|---|---|
| Hybrid lossy, 1 thread | 1,590 ms (1,580 ms), 3.9 MiB | 1,320 ms (1,315 ms), 3.9 MiB | 1,925 ms (2,100 ms), 54.2 MiB |
| Hybrid lossy, defaults | 450 ms (1,760 ms), 4.5 MiB | 380 ms (1,490 ms), 5.3 MiB | 825 ms (2,075 ms), 55.4 MiB |
| Hybrid with `.wvc`, defaults | 600 ms (2,360 ms), 5.4 MiB | 600 ms (2,350 ms), 5.7 MiB | |
| Lossless (`wavpack`), 1 thread | 1,290 ms (1,280 ms), 3.9 MiB | 1,080 ms (1,070 ms), 3.9 MiB | 1,350 ms (1,460 ms), 53.8 MiB |
| Lossless (`wavpack`), defaults | 350 ms (1,380 ms), 7.8 MiB | 300 ms (1,170 ms), 8.2 MiB | 460 ms (1,425 ms), 55.0 MiB |
| Lossless (ffmpeg), 1 thread | 960 ms (950 ms), 3.9 MiB | 820 ms (815 ms), 3.9 MiB | 1,100 ms (1,220 ms), 53.7 MiB |
| Lossless (ffmpeg), defaults | 270 ms (1,045 ms), 4.9 MiB | 230 ms (910 ms), 5.2 MiB | 450 ms (1,270 ms), 54.3 MiB |

Hybrid lossy decoding now meets the rule on both machines: on aarch64 0.58 of ffmpeg's wall
time on one thread and 0.84 at the defaults, with half its processor time and under half its
memory; on x86-64 0.69 and 0.46. Lossless files from ffmpeg's encoder meet it too, by a few
milliseconds at the defaults on aarch64.

## What still misses

**Lossless files from `wavpack`'s own encoder at the defaults on aarch64:** 85 ms against
73 ms, though Pieria is faster on one thread (334 against 517 ms) and uses 56 % of ffmpeg's
processor time. ffmpeg spreads the work over more threads than the four `Threads::default`
gives (`threads.md`): its 635 ms of processor time in 73 ms is about nine at once. Drawing level
on four threads would need one-thread decoding near 290 ms. A profile of the new build on that
file: the lossless entropy coder 64 %, the passes 22 %, the `decode` example's output 9.5 %.
The coder reads each residual through a chain of data-dependent bit counts (the count of ones,
the code's width, the sign), so a residual can't start before the one before it ends; the
experiments above that removed its branches made it slower.

**Hybrid with its correction file on x86-64** takes the same time as main, though 0.83 of it
on aarch64; why the faster passes don't show there wasn't found (that machine has no
profiler). On aarch64 it beats `wvunpack` in wall time but, as on main, peaks at 10.8 MiB
against its 6.2 MiB; x86-64 has no `wvunpack` to compare with.

For hybrid lossy decoding the time now goes to the hybrid coder (52 % of a one-thread profile
on aarch64, and its error limits 7.5 %), the passes (22 %) and the example's output (9 %).

## Same samples

Output is unchanged, byte for byte:

- **Test suites:** every existing test passes unchanged. Three new unit tests: 400 random
  stereo blocks of 0 to 16 passes of every term, weights and histories up to the 32-bit
  extremes, run together and one at a time from the observations' formulas; the logarithm
  against the branching one for every magnitude below 2^20 and the edges of every power of 2; and
  the checksum four samples a step against one at a time.
- **The timing files,** on both machines, one thread and the defaults, lossy and with the
  correction file: the same SHA-256 as main.
- **410 hybrid files** made by `wavpack` 5.9.0 from `hybrid.py`'s generated sources, as
  `docs/observations/wavpack-hybrid.md` describes, with random options: bitrates from 2.2 to
  23.9 bits a sample and in kbps, `-c`, `-s` from -1 to 1, `--use-dns`, `-j0`/`-j1`, `-cc`,
  `--cross-decorr`, `-f`, `-h`, `-hh`, `-x0` to `-x6`, `--blocksize`; 8 to 32-bit integers and
  32-bit floats; 1, 2 and 6 channels; 8 to 192 kHz; 207 with a correction file.

  | Decode | Files | Same as main | Same as reference |
  |---|---|---|---|
  | Lossy, default threads and one, against `wvunpack -i` | 410 | 410 | 406 |
  | With the correction file, against the encoder's input | 207 | 207 | 186 |

  The 25 that differ from the reference differ on main too, sample for sample, so they are not
  this change's; they are recorded here for a fix of their own. The 4 lossy files are 32-bit
  integers ramped up to full scale with their low 8 bits all ones, then held there: in later
  blocks, where `wvunpack -i` gives 0x7FFFFF00, Pieria gives 0. The 21 with correction files all
  use cross-channel passes (17 others with them decode right): Pieria refuses a correction
  block there as not matching its checksum, where `wvunpack` decodes the input exactly.
- **Damaged input:** the `wavpack` fuzz target ran 111,314 inputs in 5 minutes, seeded with
  the test files and file pairs, with no failure; then each of the 2,860 inputs of the
  resulting corpus was decoded by main's and the new `decode` example, as a file on default
  threads and on one and as a file with a correction file split where its first byte says:
  output, errors and exit status were the same for all.
