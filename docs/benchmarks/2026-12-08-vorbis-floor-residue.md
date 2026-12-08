# Vorbis floors and residues, 2026-12-08

`2026-12-07-matrix.md` had Vorbis decoding on one thread at 1.20 times ffmpeg's wall time on the
low-power x86-64 machine and 1.48 on the AVX-512 one. A profile on the arm64 desktop (the
system's sampler on a release build with line tables, 1,530 samples of a 75-minute file made by
repeating the matrix's) put 27 % of the time in the residue loop, 12 % in reading codewords,
15 % in floor 1's curve and 28 % in the inverse MDCT and its FFT. This change takes the first
three; the transform is a change of its own.

- **Floor 1's lines** (Vorbis I, 9.2.7) stepped one point at a time, each waiting on the
  error term the one before left. The state at any point follows from its distance along the
  line, so a line of 32 points or more is cut into four runs, their starting states worked
  out with one division, and the four are stepped side by side.
- **Residues** of types 1 and 2 added each vector through a match on the target and a check
  per value. Where the book's vectors are 2, 4 or 8 values, the partition is whole vectors and
  lies within its channel (or, for type 2, a stereo pair), the vectors are now added straight
  into place, with a fixed length the compiler unrolls. Anything else takes the loop as before.
- **Reading a codeword** is inlined into the residue loop.

## Method

As the matrix: the matrix's `vorbis.ogg` (5 minutes of 44.1 kHz stereo, `oggenc -q 5`),
decoded by `pieria-vorbis`'s `decode` example on one thread to `/dev/null`, against
`ffmpeg -threads 1 -i vorbis.ogg -f f32le -`; each command started through GNU time, the
commands taking turns, 7 runs each, the first not counted; median wall time with the median
processor time in brackets. Main is `59d7354`, built the same way (static
`x86_64-unknown-linux-musl`, release, no `target-cpu`). On the low-power machine ffmpeg ran
through a link of another name, since a service there lowers the priority of processes named
`ffmpeg`. The AVX-512 machine's rows ran when its 1-minute load was under 1.0 with no other
ffmpeg running. "Both" adds the transform change (`2026-12-08-vorbis-transform.md`) to this one.

| Machine | Main | This | Both | ffmpeg, 1 thread | Ratio, main → this → both |
|---|---|---|---|---|---|
| Low-power x86-64 | 666 ms (660 ms) | 606 ms (600 ms) | 498 ms (490 ms) | 548 ms (850 ms) | 1.22 → 1.10 → 0.91 |
| AVX-512 x86-64 | 169 ms (160 ms) | 157 ms (150 ms) | 133 ms (130 ms) | 116 ms (220 ms) | 1.46 → 1.35 → 1.15 |

Peak memory stays at 2.7 MiB (ffmpeg 53 and 15 MiB). On the arm64 desktop, which other work kept
busy, the processor time of the 75-minute file fell from 3.23 to 2.76 s (best of 7, the two
builds taking turns), and to 2.28 s with both changes. The arm64 desktop's wall times are left
out for that reason.

## Same output

Main and this change write the same bytes (SHA-256) for `vorbis.ogg` on both x86-64 machines,
for the 75-minute file on the desktop, and for each of the crate's 11 test files.
