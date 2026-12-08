# Parametric stereo's mixing, 2026-12-08

Three changes to parametric stereo's per-slot work, each doing less of what it did per subband:

- **Conjugated bands once a frame:** whether a hybrid band starts from the conjugate of the last
  envelope's mix was looked up in a list of band numbers for each band of each slot; it is now a
  table of 32 flags made once a frame.
- **The subbands above the split in one pass:** the slot's output read the mono and decorrelated
  rows through two lookups per subband, past a branch on the split; it now copies the hybrid
  synthesis below the split and walks the rows above it together.
- **Each decorrelator input read once:** each channel's input was taken twice a slot, once for the
  band powers and once for its filter; it is now kept between the two. The transient gains are
  untouched.

## Method

As `2026-12-08-sbr-smoothing-levels.md`: the same three files, the same commands, 7 runs each
taking turns, the first not counted; median wall time with the median processor time in
brackets. Main is `975828f`, built the same way, without #205 or #206.

## Results

| Machine | Row | Main | This | ffmpeg, 1 thread | Ratio, main → this |
|---|---|---|---|---|---|
| AVX-512 x86-64 | HE-AAC stereo | 229 ms (230 ms) | 229 ms (230 ms) | 172 ms (220 ms) | 1.34 → 1.34 |
| AVX-512 x86-64 | HE-AAC mono | 118 ms (110 ms) | 116 ms (110 ms) | 110 ms (160 ms) | 1.08 → 1.06 |
| AVX-512 x86-64 | HE-AACv2 | 303 ms (300 ms) | 301 ms (300 ms) | 176 ms (230 ms) | 1.72 → 1.71 |
| Low-power x86-64 | HE-AAC stereo | 938 ms (940 ms) | 941 ms (940 ms) | 1.19 s (1.38 s) | 0.79 → 0.79 |
| Low-power x86-64 | HE-AAC mono | 476 ms (480 ms) | 477 ms (480 ms) | 785 ms (955 ms) | 0.61 → 0.61 |
| Low-power x86-64 | HE-AACv2 | 1.26 s (1.27 s) | 1.24 s (1.25 s) | 1.13 s (1.32 s) | 1.12 → 1.10 |

Only HE-AACv2 runs this code: 1.6 % less time on the low-power machine, 0.6 % on the AVX-512
one, where an 11-run repeat gave 300 against 297 ms. Peak memory is unchanged (3.0 to 3.4 MiB).

## Same output

Main and this change write the same bytes (SHA-256) for the three files and an AAC-LC file on
both machines, and on the arm64 desktop for those and each ADTS file in `pieria-aac`'s tests. A
harness hashing everything the `aac`, `sbr` and `ps` fuzz targets' paths make, over 27,860
inputs, gives the same hashes for main and this change, built for the AVX-512 machine and for the
desktop.
