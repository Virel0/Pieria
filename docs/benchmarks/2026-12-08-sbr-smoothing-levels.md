# SBR's smoothing levels, 2026-12-08

SBR's envelope adjustment keeps each slot's gains and noise levels where ffmpeg keeps them, for
the smoothing of the slots after it and the next frame's history
(`2026-12-08-sbr-envelope-adjustment.md`). Every slot of an envelope has the same levels, but
each slot stored its own copy: 512 bytes a slot, a call to the C library's `memcpy`, slow in the
static musl builds.

The places now hold an index into the levels, one byte each (`sbr/adjust/positions.rs`). An
envelope's levels are stored once, where its first slot's place is, and its places point there.
A place an envelope doesn't reach keeps what it held, as before: when a new envelope covers the
start of an older run of places but not all of it, the older run's levels move to its first
place past the new envelope first; only that case copies levels. The slots read only the places before their own, so an envelope's places all take its
levels before its first slot is adjusted, and each frame's history still takes four copies.

## Method

As `2026-12-08-he-aac-avx2.md`: the same three files (HE-AAC stereo, HE-AAC mono and
HE-AACv2), decoded by `pieria-aac`'s `decode` example on one thread to `/dev/null`, against
`ffmpeg -threads 1 -i FILE -f f32le -`; each command started through GNU time, the commands
taking turns, 7 runs each, the first not counted; median wall time with the median processor
time in brackets. Main is `975828f`, built the same way (static `x86_64-unknown-linux-musl`,
release, no `target-cpu`), without #205. On the low-power machine ffmpeg ran through a link of
another name, since a service there lowers the priority of processes named `ffmpeg`. Each row
ran when the machine's 1-minute load was under 1.0 with no other ffmpeg running.

## Results

AVX-512 x86-64, ffmpeg 7.0.2, where #204's AVX2 code runs:

| Row | Main | This | ffmpeg, 1 thread | Ratio, main → this |
|---|---|---|---|---|
| HE-AAC stereo | 233 ms (230 ms) | 224 ms (220 ms) | 172 ms (230 ms) | 1.35 → 1.30 |
| HE-AAC mono | 114 ms (110 ms) | 110 ms (110 ms) | 107 ms (160 ms) | 1.06 → 1.03 |
| HE-AACv2 | 302 ms (300 ms) | 292 ms (290 ms) | 175 ms (230 ms) | 1.73 → 1.67 |

Low-power x86-64 (no AVX), ffmpeg 9.1:

| Row | Main | This | ffmpeg, 1 thread | Ratio, main → this |
|---|---|---|---|---|
| HE-AAC stereo | 937 ms (940 ms) | 925 ms (930 ms) | 1.19 s (1.38 s) | 0.78 → 0.78 |
| HE-AAC mono | 476 ms (480 ms) | 467 ms (470 ms) | 786 ms (955 ms) | 0.61 → 0.59 |
| HE-AACv2 | 1.26 s (1.27 s) | 1.25 s (1.26 s) | 1.13 s (1.32 s) | 1.12 → 1.11 |

Peak memory is unchanged within the runs' spread (3.2 to 3.4 MiB; ffmpeg 16 to 56 MiB).

## Same output

Main and this change write the same bytes (SHA-256) for the three files and an AAC-LC file on
both machines, and on the arm64 desktop for those and each ADTS file in `pieria-aac`'s tests. A
harness hashing everything the `aac`, `sbr` and `ps` fuzz targets' paths make, over 27,860
inputs from their corpora and the crate's test files, gives the same hashes for main and this
change, built for the AVX-512 machine and for the desktop. The existing test that runs the old
adjustment beside this one, frame after frame over random headers and settings, smoothing turned
on and off among them, gives the same bits; with the move of an older run's levels left out, it
fails.
