# Reading AAC's spectral codewords, 2026-12-08

After the change to TNS (`2026-12-08-aac-tns.md`), reading the quantized spectrum is the
largest part of AAC-LC's decoding left: a quarter of the decode example's time on the arm64
desktop, and on the low-power x86-64 machine about as much (gdb sampling a debug build). Each
codeword went through three steps that wait on each other: the code book's table gave a symbol,
a second table the symbol's values, and the sign bits after it were read by a second read, each
read loading the frame's bytes again from memory.

- **Values in the table:** a spectral book's table entry now holds the codeword's length, its
  values (a byte each) and how many of them aren't zero, so one lookup gives everything.
- **Signs with the codeword:** the 32 bits looked at for the codeword also hold its sign bits
  (a codeword and its signs take at most 20), so the reader moves past both at once.
- **A band's bits in a register:** a band is read from a 64-bit word of the frame kept in a
  register (`Window`), loaded again only once more than 32 of its bits are used, instead of
  loading the eight bytes at the position for every read. It checks reads against the frame's
  end as before, and gives the same errors at the same places.
- **Scale factor gains** 2^((sf - 200) / 4) come from a table of the 256 a band can have, worked
  out once per band and group rather than per window, where `powf` ran for each.

## Method

As `2026-12-08-aac-tns.md`: the same files and commands, one thread, 7 runs each taking turns,
the first not counted; median wall time, processor time in brackets. Main is `6a7628c`, built
the same way. This change doesn't include the TNS change; the two touch different code.

| Machine | Row | Main | This | ffmpeg, 1 thread | Ratio, main → this |
|---|---|---|---|---|---|
| Low-power x86-64 | AAC-LC | 710 ms (710 ms) | 673 ms (670 ms) | 575 ms (900 ms) | 1.23 → 1.17 |
| Low-power x86-64 | HE-AAC stereo | 1.30 s (1.30 s) | 1.29 s (1.28 s) | 1.19 s (1.39 s) | 1.09 → 1.08 |
| Low-power x86-64 | HE-AAC mono | 591 ms (590 ms) | 587 ms (590 ms) | 787 ms (960 ms) | 0.75 → 0.75 |
| Low-power x86-64 | HE-AACv2 | 1.53 s (1.53 s) | 1.53 s (1.53 s) | 1.13 s (1.32 s) | 1.35 → 1.35 |
| Low-power x86-64 | Silence, HE-AAC stereo | 1.29 s (1.28 s) | 1.27 s (1.26 s) | 1.19 s (1.54 s) | 1.08 → 1.06 |
| AVX-512 x86-64 | AAC-LC | 293 ms (290 ms) | 275 ms (270 ms) | 120 ms (225 ms) | 2.45 → 2.30 |
| AVX-512 x86-64 | HE-AAC stereo | 404 ms (400 ms) | 396 ms (390 ms) | 173 ms (230 ms) | 2.33 → 2.29 |
| AVX-512 x86-64 | HE-AAC mono | 160 ms (160 ms) | 159 ms (155 ms) | 107 ms (150 ms) | 1.50 → 1.49 |
| AVX-512 x86-64 | HE-AACv2 | 362 ms (360 ms) | 358 ms (350 ms) | 175 ms (230 ms) | 2.07 → 2.05 |
| AVX-512 x86-64 | Silence, HE-AAC stereo | 392 ms (385 ms) | 383 ms (380 ms) | 172 ms (270 ms) | 2.28 → 2.23 |

HE-AAC's bitrate is low, so its frames hold few codewords, and SBR takes most of its time.
Peak memory is unchanged (2.8 to 3.5 MiB; ffmpeg 16 to 56 MiB). On top of the TNS change, the
AVX-512 machine decoded AAC-LC in 138 ms against 153 ms with TNS alone, and the low-power one in
482 ms against 511 ms (an A/B of the two builds, best of 7).

## Same output

Main and this change write the same bytes (SHA-256) for the four files, and print the same
silences, on both x86-64 machines; on the arm64 desktop for those files and each ADTS file in
`pieria-aac`'s tests. A test reads bands of every width from valid codewords of each book, then
random bits, from every bit offset, with the reader as it was and as it is: the same lines, the
same errors and the same position after.
