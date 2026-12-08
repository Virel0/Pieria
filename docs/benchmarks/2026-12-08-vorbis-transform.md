# The inverse MDCT Vorbis and AAC share, 2026-12-08

`2026-12-07-matrix.md` had Vorbis decoding on one thread at 1.20 times ffmpeg's wall time on the
low-power x86-64 machine and 1.48 on the AVX-512 one, and AAC-LC at 1.44 and 2.69. Both run
`pieria-vorbis`'s inverse MDCT and its FFT (AAC through `Imdct` and, for SBR's filter banks,
`Fft`). A profile on the arm64 desktop put 28 % of Vorbis's time there, and the disassembly of
`Fft::run` held no vector instruction: the compiler had kept every pass scalar.

- **The FFT's passes** now go four butterflies at a time through arrays of four floats, the form
  the compiler turns into SSE2 and NEON instructions. Each lane does the scalar arithmetic, in
  the same order, without fused multiply-adds, so the results are the same bits.
- **The first rotation and the FFT's first two stages** run as one pass: each group of four
  places the stages join takes its inputs from four runs of the input that go up in order, four
  groups side by side, so the input is read in order and only the groups' stores land in
  bit-reversed places.
- **The second rotation** runs four values at a time, and the unfolding into the block's four
  quarters writes each quarter in order, pairs of samples taking one output counting up and one
  counting down, where it wrote each sample through a bounds check at a computed place before.

## Method

As the matrix: its `vorbis.ogg` (5 minutes of 44.1 kHz stereo, `oggenc -q 5`), `aac-lc.aac`
(5 minutes of 48 kHz stereo at 192 kbit/s) and `he-stereo.aac` (HE-AAC at 64 kbit/s), decoded by
each crate's `decode` example on one thread to `/dev/null`, against `ffmpeg -threads 1 -i FILE
-f f32le -`; each command started through GNU time, the commands taking turns, 7 runs each, the
first not counted; median wall time with the median processor time in brackets. Main is
`59d7354`, built the same way (static `x86_64-unknown-linux-musl`, release, no `target-cpu`). On
the low-power machine ffmpeg ran through a link of another name, since a service there lowers
the priority of processes named `ffmpeg`. The AVX-512 machine's rows ran when its 1-minute load
was under 1.0 with no other ffmpeg running. "Both" adds the floor and residue change
(`2026-12-08-vorbis-floor-residue.md`).

| Machine | Row | Main | This | Both | ffmpeg, 1 thread | Ratio, main → this |
|---|---|---|---|---|---|---|
| Low-power x86-64 | Vorbis | 666 ms (660 ms) | 559 ms (550 ms) | 498 ms (490 ms) | 548 ms (850 ms) | 1.22 → 1.02 |
| Low-power x86-64 | AAC-LC | 842 ms (840 ms) | 721 ms (720 ms) | | 574 ms (900 ms) | 1.47 → 1.25 |
| Low-power x86-64 | HE-AAC stereo | 1.42 s (1.41 s) | 1.41 s (1.41 s) | | 1.19 s (1.38 s) | 1.19 → 1.19 |
| AVX-512 x86-64 | Vorbis | 169 ms (160 ms) | 148 ms (140 ms) | 133 ms (130 ms) | 116 ms (220 ms) | 1.46 → 1.27 |
| AVX-512 x86-64 | AAC-LC | 325 ms (320 ms) | 299 ms (290 ms) | | 122 ms (230 ms) | 2.67 → 2.46 |
| AVX-512 x86-64 | HE-AAC stereo | 437 ms (430 ms) | 434 ms (430 ms) | | 172 ms (230 ms) | 2.54 → 2.52 |

Peak memory is unchanged (2.7 to 3.1 MiB; ffmpeg 15 to 56 MiB). HE-AAC's time is mostly SBR's,
whose 32-point FFT gains little. A microbenchmark of `Imdct::inverse` at N = 2048 on the
low-power machine took 4.5 µs against main's 8.7 µs, and `Fft::run` at 512 points 2.1 µs
against 4.7 µs. On the arm64 desktop, which other work kept busy, the processor time of a
75-minute Vorbis file (the matrix's, repeated) fell from 3.26 to 2.78 s, and of `aac-lc.aac`
from 215 to 181 ms (best of 7, the builds taking turns); its wall times are left out for that
reason.

## Same output

Main and this change write the same bytes (SHA-256) for `vorbis.ogg`, `aac-lc.aac` and
`he-stereo.aac` on both x86-64 machines; on the desktop for the 75-minute Vorbis file, the
matrix's three AAC files (LC, HE stereo and HE mono) and each of `pieria-vorbis`'s 11 test
files. `pieria-aac`'s tests (LC, SBR, PS and the rest) pass unchanged, and a new test compares
`Imdct::inverse` with the transform worked one value at a time at every block size from 64 to
8192, bit for bit.
