# WavPack lossless decoding, faster: the coder from the bits at hand, 2026-12-16

`2026-12-15-wavpack-hybrid-speed.md` left one row short of the speed rule
(`speed-and-memory.md`): lossless files from `wavpack`'s own encoder at both tools' defaults on
the desktop-class aarch64 machine, 85 ms against ffmpeg's 73 ms. This change decodes them in
0.83 of main's time on one thread there and 0.81 at the defaults: 70 ms against ffmpeg's
71 to 81 ms, depending on the machine's other work. That meets the rule, by a few
milliseconds where the machine is quietest. On the low-power x86-64 machine, where every row
already met it, the change gains 3 % to 5 % on lossless files.

## Where the time went

A profile of main (`9fe34716`) decoding a 25-minute lossless file from `wavpack` on one thread
on aarch64 (Instruments' time profiler, 1,695 samples, attributed to source lines): the bit
reader 37 %, the rest of the entropy coder and the arithmetic inlined into it about 30 %, the
decorrelation passes about 15 %, the rest mostly the `decode` example's output. Within the
reader, its top-up (a branch on whether fewer than 32 bits are left, then four bytes in) took
21 % on its own: each residual read its count of ones, its code, the code's extra bit and its
sign one at a time, each topping up first.

Taking parts out of a build made for the purpose (not kept): the passes took about 75 ms of a
286 ms run, the block checksum 12 ms, the coder with the output and the rest about 199 ms.

## What changed

- **The coder from the bits at hand.** Before each residual the reader tops its word up to at
  least 56 bits with the next eight bytes, where there are eight, in one step without a
  branch: a byte only partly taken is taken again on the next top-up, its bits landing where
  they already are. A residual whose count of ones is below 16 fits in 49 bits (the count and
  its zero, a code of at most 32 bits, the sign), so it is decoded from that word with shifts
  and masks and the reader moves on once. Longer counts, runs of zeros and a block's last
  few bytes take the old way, a part at a time.
- **The checksum in eight lanes.** Lane `j` gathers every eighth sample from the `j`th as
  `3^8·lane + sample`, the last lane starting from all ones; `3^7·lane0 + … + lane7` is then
  the same sum modulo 2^32, and the eight chains are independent, where four samples a step
  still made one chain of a multiply and an add per step.

Tried and dropped, each timed on one thread on aarch64 against the step before:

- The count, its parity held over and the ranges chosen without branches: 16 % slower; the
  parity alone without branches: 10 % slower. The coder's branches follow the data, but taking
  them out puts the count's bit scan and the range's selection on every residual's chain.
- The reader's word stored inverted, so that the count of ones is a count of trailing zeros
  (one instruction fewer on aarch64), and the position after the sign worked out before the
  code's extra bit: no measurable change.
- The coder's slow path inlined so that the reader stays in registers: no measurable change.
- The coder run inside the passes' loop, a frame at a time, so that its chain and the passes'
  overlap: 16 % slower and 400 KB more code.
- The passes over both channels as pairs of lanes, for the compiler to vectorize: it didn't,
  and the loop was 12 % slower.
- Fewer frames per worker job (4 or 2 instead of 8): the same wall time, 2 to 3 MiB less
  memory. Left as it is, as it isn't speed.

No SIMD, no `unsafe`, no new dependencies, and no change to the thread count.

## Method

As `2026-12-15-wavpack-hybrid-speed.md`: the same three files from `cd.wav` (5 minutes of
44.1 kHz 16-bit stereo), the crate's `decode` example to `/dev/null`, "main" at `9fe34716` and
"new" this change, release builds (on x86-64 static `x86_64-unknown-linux-musl`), ffmpeg as
`ffmpeg -v error -nostdin [-threads 1] -i IN -f s32le -`, `wvunpack -q -y -r hybrid.wv -o -` with
the correction file. The commands took turns, a first run not counted, then the median wall
time, the median processor time in brackets, and the largest peak memory: 9 runs each on
aarch64, 6 on x86-64 (there through GNU time, whose clock counts 10 ms steps).

- Desktop-class aarch64, 16 cores, ffmpeg 9.0.2, wavpack 5.9.0. Other work kept the 1-minute
  load average between 9 and 11 during the table's runs (18 to 19 over 15 minutes), which may
  slow ffmpeg's many threads more than Pieria's four; the lossless row at the defaults was
  therefore also run at quieter times, below.
- Low-power x86-64, 4 cores, ffmpeg 9.1, load average 0.6 before the runs.

## Results

Desktop-class aarch64:

| | Main | New | ffmpeg (`wvunpack` with `.wvc`) |
|---|---|---|---|
| Hybrid lossy, 1 thread | 383 ms (381 ms), 3.1 MiB | 372 ms (370 ms), 3.1 MiB | 643 ms (717 ms), 16.5 MiB |
| Hybrid lossy, defaults | 94 ms (396 ms), 8.5 MiB | 91 ms (385 ms), 8.2 MiB | 113 ms (795 ms), 19.8 MiB |
| Hybrid with `.wvc`, defaults | 187 ms (774 ms), 10.3 MiB | 182 ms (754 ms), 10.7 MiB | 229 ms (835 ms), 6.2 MiB |
| Lossless (`wavpack`), 1 thread | 343 ms (342 ms), 2.9 MiB | 285 ms (283 ms), 2.9 MiB | 527 ms (568 ms), 15.9 MiB |
| Lossless (`wavpack`), defaults | 86 ms (355 ms), 13.5 MiB | 70 ms (293 ms), 12.4 MiB | 81 ms (658 ms), 19.8 MiB |
| Lossless (ffmpeg), 1 thread | 325 ms (323 ms), 2.8 MiB | 261 ms (259 ms), 2.8 MiB | 461 ms (538 ms), 15.4 MiB |
| Lossless (ffmpeg), defaults | 79 ms (337 ms), 5.9 MiB | 62 ms (271 ms), 5.9 MiB | 87 ms (632 ms), 17.9 MiB |

The lossless row at the defaults, run alone at other times (medians, with the fastest run):

| Load average | Runs | Main | New | ffmpeg |
|---|---|---|---|---|
| 4.1 | 15 | 85 ms (84) | 70 ms (69) | 71 ms (70) |
| 6.5 | 9 | 85 ms (84) | 72 ms (72) | 75 ms (69) |
| 8.9 | 21 | 85 ms (85), 13.0 MiB | 70 ms (69), 14.8 MiB | 77 ms (77), 19.6 MiB |

(The 4.1 row ran a build that gives the same binary as this change; the 6.5 row ran it
without the checksum in lanes.)

Low-power x86-64:

| | Main | New | ffmpeg |
|---|---|---|---|
| Hybrid lossy, 1 thread | 1,305 ms (1,295 ms), 3.9 MiB | 1,300 ms (1,290 ms), 3.9 MiB | 1,930 ms (2,090 ms), 54.0 MiB |
| Hybrid lossy, defaults | 380 ms (1,470 ms), 5.8 MiB | 380 ms (1,470 ms), 5.2 MiB | 840 ms (2,070 ms), 55.5 MiB |
| Hybrid with `.wvc`, defaults | 590 ms (2,330 ms), 5.6 MiB | 590 ms (2,325 ms), 5.7 MiB | |
| Lossless (`wavpack`), 1 thread | 1,060 ms (1,060 ms), 3.9 MiB | 1,030 ms (1,020 ms), 3.9 MiB | 1,350 ms (1,460 ms), 53.8 MiB |
| Lossless (`wavpack`), defaults | 290 ms (1,155 ms), 9.6 MiB | 280 ms (1,110 ms), 8.2 MiB | 455 ms (1,420 ms), 54.9 MiB |
| Lossless (ffmpeg), 1 thread | 810 ms (800 ms), 3.9 MiB | 770 ms (770 ms), 3.9 MiB | 1,100 ms (1,215 ms), 53.3 MiB |
| Lossless (ffmpeg), defaults | 230 ms (900 ms), 5.1 MiB | 220 ms (870 ms), 5.3 MiB | 460 ms (1,270 ms), 54.3 MiB |

On aarch64 lossless decoding now meets the rule for files from either encoder: 0.54 of
ffmpeg's wall time on one thread for `wavpack`'s files, and 70 ms against 71 to 81 ms at the
defaults with under half its processor time and less memory (12.4 to 14.8 MiB against 19.6 to
19.8 MiB). The margin at the defaults is small: ffmpeg's fastest quiet runs took 69 to 70 ms,
Pieria's 69. Hybrid files, which share only the checksum with this change, gain 2 % to 3 %.

On x86-64 the gain is small, 3 % to 5 % on one thread for lossless files and none for hybrid
ones, which keep their own coder; every row there already met the rule and still does.

## Where the time goes now

A profile of the new build on the same 25 minutes on one thread (1,417 samples): the block's
decoding outside the passes, almost all of it the entropy coder, 58 %; the passes 26 %; the
example's output 11 %. Much of the coder's time goes to its branches: the processor's counters
(Instruments' CPU Counters) put about a quarter of its issue slots over the whole one-thread
run, passes included, in work discarded after a misprediction. A residual's count of ones,
and whether its parity holds a zero over, are as hard to foresee as the audio, and every way
tried of doing without those branches lengthened each residual's chain by more than the
mispredictions cost.

The passes are bound by their arithmetic, several operations a pass, channel and sample; two
channels in one vector register would about halve them, but the compiler doesn't vectorize them, so
that would take the SIMD rules of `simd.md`. At the defaults the 4 threads of
`Threads::default()` (`threads.md`) decode in parallel almost perfectly: 293 ms of processor
time in 70 ms. ffmpeg, at about 9 threads at once, would draw level again with any slowdown of
a few per cent; more headroom on this row would come from SIMD passes, or a different thread
count for the defaults, which is the owner's decision in `threads.md` and isn't changed here.

## Same samples

Output is unchanged, byte for byte:

- **Test suites:** every existing test passes unchanged. Three new unit tests: 4,000 random
  bitstreams (random bytes, mostly ones so that counts run long and escape, mostly zeros),
  with medians below 2, middling and near the 32-bit extremes, mono and stereo, decoded both
  from the bits at hand and a part at a time, residual for residual, with the same medians and
  position after; the reader's 56-bit top-ups against its reads; and the checksum in lanes
  against one sample at a time for 0 to 100 samples.
- **The timing files,** on both machines, one thread and the defaults, lossless, lossy and
  with the correction file: the same SHA-256 as main.
- **410 hybrid files** made by `wavpack` 5.9.0 from `hybrid.py`'s generated sources with
  random options, with #386's generator script, and **410 lossless files**
  made the same way with random lossless options (`-f`, `-h`, `-hh`, `-x0` to `-x6`,
  `-j0`/`-j1`, `--blocksize`, `--merge-blocks`); 8 to 32-bit integers and 32-bit floats; 1, 2
  and 6 channels; 8 to 192 kHz.

  | Decode | Files | Same as main | Same as reference |
  |---|---|---|---|
  | Lossless, default threads and one, against the encoder's input | 410 | 410 | 410 |
  | Hybrid lossy, default threads and one, against `wvunpack -i` | 410 | 410 | 410 |
  | Hybrid with the correction file, against the encoder's input | 207 | 207 | 207 |

  #386 recorded 25 of its files as differing from the reference; none of these does, on main
  or with this change.
- **Damaged input:** the `wavpack` fuzz target ran 124,595 inputs in 309 seconds, seeded with
  #386's corpus and the test files, with libFuzzer forking and going on after a failure. It
  stopped at one seed and found three more inputs that fail its check that integer samples stay
  within their bit depth. All four fail the same way on main: the check passes on them at
  `dbf899fa` (#387) and fails from `9fe34716` (#388), so they are #388's, recorded here for a
  fix of their own. Each of the 2,815 inputs of the resulting corpus, and the four, were then
  decoded by main's and the new `decode` example, as a file on default threads and on one and
  as a file with a correction file split where its first byte says: output, errors and exit
  status were the same for all 8,457 runs.
