# SBR's joined slots, 2026-12-08

Before synthesis, SBR joins each of a frame's 32 slots from three places: the core's subbands
below the range, the high band from the copies (or, in the slots the last frame's envelopes
reached, from that frame), and nothing above the range's end. It copied the whole high band
row into the slot through an `Option` of the row, a 512-byte value, then wrote the core's
subbands over its start and cleared its end. That is two or three passes over 512 bytes a slot,
most of them calls to the C library's `memcpy`, slow in the static musl builds.

Each part of the slot is now written once, in place: the core's subbands, nothing where the range
ended below them, the high band, then nothing. On the AVX-512 machine, with #204's AVX2 code,
a build that skipped the join altogether, which decodes wrongly, saved 19 to 20 ms of HE-AAC
stereo's 231 to 233 ms; writing each part once saved 9 ms (228 to 219 ms).

## Method

As `2026-12-08-sbr-envelope-adjustment.md`: the same three files (HE-AAC stereo, HE-AAC mono and
HE-AACv2), decoded by `pieria-aac`'s `decode` example on one thread to `/dev/null`, against
`ffmpeg -threads 1 -i FILE -f f32le -`; each command started through GNU time, the commands
taking turns, 7 runs each, the first not counted; median wall time with the median processor time
in brackets. Main is `dcdfe27`, built the same way (static `x86_64-unknown-linux-musl`, release,
no `target-cpu`), without #204. On the low-power machine ffmpeg ran through a link of another
name, since a service there lowers the priority of processes named `ffmpeg`. Each row ran when
the machine's 1-minute load was under 1.0 with no other ffmpeg running.

## Results

AVX-512 x86-64, ffmpeg 7.0.2:

| Row | Main | This | ffmpeg, 1 thread | Ratio, main → this |
|---|---|---|---|---|
| HE-AAC stereo | 261 ms (260 ms) | 248 ms (240 ms) | 172 ms (230 ms) | 1.51 → 1.44 |
| HE-AAC mono | 129 ms (125 ms) | 125 ms (120 ms) | 107 ms (160 ms) | 1.21 → 1.16 |
| HE-AACv2 | 329 ms (320 ms) | 325 ms (320 ms) | 175 ms (230 ms) | 1.88 → 1.86 |

Low-power x86-64 (no AVX), ffmpeg 9.1:

| Row | Main | This | ffmpeg, 1 thread | Ratio, main → this |
|---|---|---|---|---|
| HE-AAC stereo | 940 ms (940 ms) | 918 ms (920 ms) | 1.19 s (1.38 s) | 0.79 → 0.77 |
| HE-AAC mono | 473 ms (470 ms) | 464 ms (465 ms) | 786 ms (950 ms) | 0.60 → 0.59 |
| HE-AACv2 | 1.27 s (1.28 s) | 1.26 s (1.26 s) | 1.13 s (1.32 s) | 1.13 → 1.11 |

Peak memory is unchanged (3.0 to 3.2 MiB; ffmpeg 16 to 56 MiB).

## Same output

Main and this change write the same bytes (SHA-256) for the three files and an AAC-LC file on
both machines, and on the arm64 desktop for those and each ADTS file in `pieria-aac`'s tests. A
harness hashing everything the `aac`, `sbr` and `ps` fuzz targets' paths make, over 27,860
inputs from their corpora and the crate's test files, gives the same hashes for main and this
change, built for the AVX-512 machine and for the desktop.
