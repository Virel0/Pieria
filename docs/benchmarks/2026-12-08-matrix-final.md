# Pieria against ffmpeg, the whole matrix before stage 3, 2026-12-08

Every decoder and job Pieria has, timed against the ffmpeg command doing the same work on three
machines, to show where Pieria stands before stage 3. It repeats `2026-12-07-matrix.md` at main
`d6439c0` (after #207), 57 commits later, with three new rows and the arm64 desktop's column,
which that run left pending. Nothing in Pieria changed for this.

## Method

As `2026-12-07-matrix.md`, with its scripts, files and ffmpeg commands. Every row ran two
pairs:

- **One thread each:** Pieria with `--threads 1` (or the decode example's `threads 1`), against
  ffmpeg with `-threads 1` before `-i`, after it too where ffmpeg encodes, and
  `-filter_threads 1 -filter_complex_threads 1` where filters run. `-threads 1` still leaves
  ffmpeg demuxing, decoding, filtering, encoding and muxing on threads of their own, so its
  processor time is above its wall time on most rows. The tables give both, and a ratio of
  each.
- **Defaults:** both as they start without a thread option. For Pieria that is now the dynamic
  default of `docs/decisions/threads.md`: `convert` and `silence` take `Threads::free()`, every
  core of an idle Linux machine (4 on the low-power machine, 8 on the AVX-512 one), and
  `loudness` at most 4 of them. The desktop's operating system has no `/proc`, so there
  `free()` gives what `Threads::default()` does: 4 of its 16 cores. The decode examples and
  `remux` take `Threads::default()`, at most 4. ffmpeg takes all the machine's processors.

No thread option: probe and keyframes on either side; Pieria's decode examples for MP3, MP2,
AAC, DTS and PCM (the AAC one writes on a second thread) and `resample`; the audio-only remux,
which runs on one thread. In those rows the same Pieria command ran in both pairs. Since
2026-12-07 the ALAC and WavPack examples take a thread count, so their two pairs now differ.

Timing follows `bench/benchmark.py`'s `run()`: each command started through GNU time on Linux
(`os.wait4` on the desktop), which gives the peak memory and the processor time (user and
system; on Linux in steps of 10 ms, so the CPU ratio is left out, as "–", where either side
used under 20 ms). Each row's commands took turns, 7 runs each; the first run is not counted;
the tables give the median wall time, the median processor time in brackets, and the largest
peak memory of the other six. Decoders write raw PCM to `/dev/null`; jobs that write files
wrote to the machine's disk, into a folder emptied before each run. A **ratio** is Pieria's
median over ffmpeg's: above 1 (in bold), Pieria is slower.

Pieria for Linux was built as the project builds Linux binaries: static,
`x86_64-unknown-linux-musl`, release, no `target-cpu`, with Rust 1.99; the same binaries ran on
both Linux machines. Since 2026-12-07 the AAC, AC-3, DTS, Opus and Vorbis decoders choose AVX2
paths (and FMA for Opus) at run time where the processor has them; nothing uses AVX-512.
On the desktop it was a native release build of the same commit.

Before timing, every command ran once on each machine and exited 0. Each decoder wrote as many
bytes as ffmpeg, except MP3, where Pieria's example keeps the encoder's delay and padding
(14,976 bytes more). The remuxes wrote as many segments as ffmpeg: 50 for each copy with video,
51 for the audio alone.

How each machine was kept quiet:

- **arm64 desktop**, 16 cores (12 fast, 4 efficient), ffmpeg 9.0.2. Before each row the script
  checked that no compiler was running, and would have paused and redone the row; none ran.
  Other programs stayed open; the 1-minute load was 3.3 at the start and 4.1
  at the end.
- **Low-power x86-64**, 4 cores with SSE4.2 and no AVX, ffmpeg 9.1 (distribution build). A
  service there lowers the priority of processes named `ffmpeg`, so ffmpeg and ffprobe ran
  through links of other names. Before each row the script waited until other processes used
  under 0.2 of a processor (from `/proc/stat`, over 2 s) and no other ffmpeg ran; after it, it
  compared the processor time `/proc/stat` counted during the row with its own commands', and
  would have redone the row if others had used more than 0.15 of a processor on average. No row
  waited or was redone: the most others used in a row was 0.05.
- **AVX-512 x86-64**, 8 cores with 2 hardware threads each, AVX2 and AVX-512, ffmpeg 7.0.2
  (static build). Other services run on it. Before each row the script waited until the
  1-minute load was under 1.0 and no ffmpeg ran, and checked again after it, with the same
  `/proc/stat` check. It waited eight times, 20 s each, for the load to fall; the two MP4 and Matroska probe
  rows were redone (the check is noisy on rows that take a few milliseconds), and ran once more
  at the end, with the same results. Its ffprobe crashes on transport streams
  (`2026-12-05.md`), so the MPEG-TS probe and keyframe rows are left out there.

## Files

The 2026-12-07 files (its table has the recipes), and three new ones, generated on the desktop
and not committed:

| File | Made from | Codec | Length | Size |
|---|---|---|---|---|
| `he-v2.aac` | the HE-AAC files' source, 48 kHz stereo | `afconvert -f adts -d aacp -b 32000`, as `2026-12-07-he-aac-v2.md` | 5 min | 1.3 MB |
| `he-v2-quiet.aac` | a 440 Hz tone at 44.1 kHz stereo, 10 s of it then 290 s of digital silence, as `2026-12-08-aac-ps-subnormals.md` | HE-AACv2, 15 kbit/s | 5 min | 152 KB |
| `music.m4a` | `cd.wav` | ffmpeg's `aac`, 256 kbit/s | 5 min | 9.7 MB |

The new rows: **HE-AACv2** and **HE-AACv2, tone then silence** decode as the other AAC rows
(`pieria-aac`'s `decode` example; `ffmpeg -c:a aac -f aac -i FILE -f f32le -`). **Remux audio
alone to MPEG-TS** is `2026-12-07-remux-audio.md`'s pair on `music.m4a`: `pieria remux FILE DIR
--audio 0 --format ts --starts ...` with the first frame's time and every 6 s after, against
ffmpeg's HLS copy with Melete's copy options, no video and `-hls_time 6`.

## arm64 desktop, ffmpeg 9.0.2

| Row | Pieria, 1 thread | ffmpeg, 1 thread | Wall ratio | CPU ratio | Pieria, default | ffmpeg, default | Wall ratio | Peak MiB, 1 thread | Peak MiB, default |
|---|---|---|---|---|---|---|---|---|---|
| FLAC (ffmpeg's encoder) | 90 ms (88 ms) | 298 ms (393 ms) | 0.30 | 0.22 | 27 ms (121 ms) | 71 ms (452 ms) | 0.39 | 4.0 / 15.6 | 6.9 / 17.1 |
| FLAC (libFLAC) | 91 ms (89 ms) | 288 ms (382 ms) | 0.31 | 0.23 | 27 ms (120 ms) | 73 ms (442 ms) | 0.37 | 4.1 / 15.3 | 7.0 / 17.1 |
| ALAC | 305 ms (304 ms) | 590 ms (666 ms) | 0.52 | 0.46 | 78 ms (319 ms) | 88 ms (807 ms) | 0.89 | 2.8 / 15.5 | 5.4 / 18.3 |
| MP3 | 138 ms (136 ms) | 250 ms (458 ms) | 0.55 | 0.30 | 137 ms (136 ms) | 250 ms (459 ms) | 0.55 | 10.0 / 15.5 | 10.0 / 15.5 |
| MP2 | 88 ms (86 ms) | 161 ms (393 ms) | 0.55 | 0.22 | 88 ms (87 ms) | 162 ms (394 ms) | 0.55 | 11.8 / 15.4 | 11.8 / 15.4 |
| AAC-LC | 164 ms (166 ms) | 242 ms (512 ms) | 0.68 | 0.32 | 164 ms (166 ms) | 242 ms (510 ms) | 0.68 | 4.0 / 15.7 | 4.0 / 15.6 |
| HE-AAC stereo | 315 ms (318 ms) | 365 ms (500 ms) | 0.86 | 0.64 | 313 ms (315 ms) | 365 ms (499 ms) | 0.86 | 4.4 / 15.5 | 4.4 / 15.4 |
| HE-AAC mono | 160 ms (161 ms) | 234 ms (357 ms) | 0.68 | 0.45 | 159 ms (161 ms) | 235 ms (359 ms) | 0.68 | 4.5 / 16.0 | 6.3 / 16.1 |
| HE-AACv2 | 417 ms (419 ms) | 337 ms (477 ms) | **1.23** | 0.88 | 415 ms (417 ms) | 342 ms (481 ms) | **1.21** | 4.4 / 16.2 | 4.4 / 16.0 |
| HE-AACv2, tone then silence | 335 ms (336 ms) | 295 ms (427 ms) | **1.13** | 0.79 | 336 ms (338 ms) | 303 ms (427 ms) | **1.11** | 4.3 / 16.0 | 4.5 / 16.0 |
| AC-3 5.1 | 206 ms (204 ms) | 230 ms (366 ms) | 0.90 | 0.56 | 54 ms (236 ms) | 228 ms (365 ms) | 0.24 | 2.9 / 16.6 | 7.2 / 16.3 |
| E-AC-3 5.1 | 203 ms (202 ms) | 227 ms (359 ms) | 0.90 | 0.56 | 54 ms (234 ms) | 226 ms (360 ms) | 0.24 | 2.9 / 16.0 | 7.2 / 16.1 |
| DTS core 5.1 | 374 ms (373 ms) | 428 ms (808 ms) | 0.87 | 0.46 | 375 ms (373 ms) | 427 ms (801 ms) | 0.88 | 2.9 / 15.9 | 2.9 / 16.0 |
| Opus mono | 179 ms (188 ms) | 323 ms (594 ms) | 0.55 | 0.32 | 176 ms (188 ms) | 324 ms (595 ms) | 0.54 | 3.4 / 15.4 | 3.2 / 15.4 |
| Opus stereo | 352 ms (369 ms) | 529 ms (806 ms) | 0.67 | 0.46 | 351 ms (371 ms) | 530 ms (806 ms) | 0.66 | 3.4 / 15.4 | 3.8 / 15.5 |
| Opus 5.1 | 1.10 s (1.15 s) | 1.45 s (1.75 s) | 0.76 | 0.65 | 377 ms (1.21 s) | 1.44 s (1.76 s) | 0.26 | 5.3 / 16.3 | 7.4 / 16.4 |
| Vorbis | 146 ms (144 ms) | 220 ms (454 ms) | 0.66 | 0.32 | 39 ms (177 ms) | 220 ms (458 ms) | 0.18 | 4.2 / 15.5 | 6.0 / 16.0 |
| WavPack | 420 ms (418 ms) | 467 ms (542 ms) | 0.90 | 0.77 | 104 ms (445 ms) | 77 ms (617 ms) | **1.35** | 2.8 / 15.1 | 5.3 / 17.9 |
| PCM (WAV) | 22 ms (21 ms) | 80 ms (150 ms) | 0.28 | 0.14 | 22 ms (21 ms) | 79 ms (150 ms) | 0.28 | 3.1 / 16.8 | 3.1 / 16.3 |
| Convert to ALAC | 575 ms (546 ms) | 749 ms (1.09 s) | 0.77 | 0.50 | 169 ms (623 ms) | 746 ms (1.11 s) | 0.23 | 3.9 / 15.9 | 13.9 / 17.4 |
| Convert to E-AC-3 | 702 ms (700 ms) | 916 ms (1.59 s) | 0.77 | 0.44 | 191 ms (843 ms) | 903 ms (1.61 s) | 0.21 | 5.1 / 16.1 | 15.0 / 17.4 |
| Convert to AC-3 | 723 ms (720 ms) | 897 ms (1.58 s) | 0.81 | 0.46 | 197 ms (863 ms) | 885 ms (1.59 s) | 0.22 | 5.1 / 16.0 | 15.1 / 17.3 |
| Convert to MP3 | 1.38 s (1.38 s) | 2.42 s (2.82 s) | 0.57 | 0.49 | 518 ms (1.65 s) | 2.43 s (2.86 s) | 0.21 | 6.4 / 15.6 | 13.9 / 17.1 |
| Downmix 5.1 to stereo ALAC | 502 ms (496 ms) | 505 ms (1.13 s) | 0.99 | 0.44 | 149 ms (605 ms) | 480 ms (1.14 s) | 0.31 | 3.9 / 16.2 | 14.1 / 17.4 |
| Loudness, FLAC | 510 ms (508 ms) | 8.28 s (8.64 s) | 0.06 | 0.06 | 426 ms (544 ms) | 8.30 s (8.68 s) | 0.05 | 4.0 / 67.1 | 11.2 / 67.7 |
| Loudness, AC-3 | 891 ms (890 ms) | 12.88 s (13.19 s) | 0.07 | 0.07 | 715 ms (900 ms) | 12.88 s (13.19 s) | 0.06 | 3.7 / 170.7 | 9.1 / 171.9 |
| Silence, FLAC | 94 ms (92 ms) | 295 ms (407 ms) | 0.32 | 0.23 | 27 ms (130 ms) | 74 ms (471 ms) | 0.37 | 3.3 / 14.7 | 8.2 / 16.2 |
| Silence, AC-3 | 189 ms (187 ms) | 230 ms (397 ms) | 0.82 | 0.47 | 189 ms (194 ms) | 229 ms (398 ms) | 0.83 | 2.6 / 15.5 | 6.0 / 15.8 |
| Resample 44.1 to 48 kHz | 256 ms (255 ms) | 188 ms (270 ms) | **1.36** | 0.94 | 257 ms (256 ms) | 189 ms (274 ms) | **1.36** | 3.2 / 14.5 | 3.2 / 15.5 |
| Resample, ffmpeg `filter_size=128` | 259 ms (256 ms) | 514 ms (597 ms) | 0.50 | 0.43 | 254 ms (252 ms) | 514 ms (597 ms) | 0.49 | 3.2 / 15.1 | 3.2 / 15.6 |
| Probe, Matroska | 2.8 ms (1.8 ms) | 22 ms (21 ms) | 0.13 | 0.08 | 2.8 ms (1.8 ms) | 22 ms (21 ms) | 0.13 | 2.8 / 18.2 | 2.8 / 18.2 |
| Probe, MP4 | 3.2 ms (2.0 ms) | 24 ms (23 ms) | 0.13 | 0.09 | 3.2 ms (2.0 ms) | 24 ms (23 ms) | 0.13 | 3.2 / 19.2 | 3.2 / 19.2 |
| Probe, MPEG-TS | 3.6 ms (2.5 ms) | 25 ms (24 ms) | 0.14 | 0.10 | 3.6 ms (2.5 ms) | 25 ms (24 ms) | 0.14 | 3.1 / 20.6 | 3.1 / 20.6 |
| Keyframes, Matroska | 3.1 ms (2.0 ms) | 48 ms (46 ms) | 0.06 | 0.04 | 3.1 ms (2.0 ms) | 48 ms (46 ms) | 0.06 | 2.8 / 18.4 | 2.8 / 18.4 |
| Keyframes, MP4 | 3.4 ms (2.2 ms) | 50 ms (47 ms) | 0.07 | 0.05 | 3.4 ms (2.2 ms) | 50 ms (47 ms) | 0.07 | 3.3 / 19.3 | 3.3 / 19.3 |
| Keyframes, MPEG-TS | 26 ms (25 ms) | 61 ms (58 ms) | 0.43 | 0.43 | 26 ms (25 ms) | 61 ms (58 ms) | 0.43 | 3.2 / 21.3 | 3.2 / 21.3 |
| Remux to MPEG-TS | 80 ms (53 ms) | 109 ms (133 ms) | 0.73 | 0.40 | 47 ms (53 ms) | 101 ms (132 ms) | 0.47 | 8.6 / 22.8 | 13.6 / 23.8 |
| Remux to fMP4 | 52 ms (43 ms) | 93 ms (111 ms) | 0.56 | 0.39 | 37 ms (47 ms) | 89 ms (111 ms) | 0.42 | 10.2 / 22.4 | 15.3 / 22.2 |
| Remux audio alone to MPEG-TS | 27 ms (25 ms) | 58 ms (66 ms) | 0.46 | 0.39 | 27 ms (26 ms) | 57 ms (66 ms) | 0.47 | 3.5 / 15.9 | 3.5 / 15.8 |

## Low-power x86-64, Linux, ffmpeg 9.1

| Row | Pieria, 1 thread | ffmpeg, 1 thread | Wall ratio | CPU ratio | Pieria, default | ffmpeg, default | Wall ratio | Peak MiB, 1 thread | Peak MiB, default |
|---|---|---|---|---|---|---|---|---|---|
| FLAC (ffmpeg's encoder) | 331 ms (320 ms) | 523 ms (660 ms) | 0.63 | 0.48 | 123 ms (420 ms) | 272 ms (695 ms) | 0.45 | 3.2 / 52.6 | 7.9 / 52.9 |
| FLAC (libFLAC) | 337 ms (320 ms) | 531 ms (665 ms) | 0.63 | 0.48 | 127 ms (430 ms) | 272 ms (700 ms) | 0.47 | 3.2 / 52.5 | 5.9 / 52.7 |
| ALAC | 1.24 s (1.22 s) | 1.30 s (1.42 s) | 0.96 | 0.86 | 330 ms (1.28 s) | 516 ms (1.47 s) | 0.64 | 1.8 / 52.2 | 4.6 / 53.0 |
| MP3 | 413 ms (400 ms) | 433 ms (700 ms) | 0.95 | 0.57 | 413 ms (400 ms) | 432 ms (710 ms) | 0.96 | 8.6 / 54.6 | 8.7 / 54.8 |
| MP2 | 282 ms (270 ms) | 339 ms (610 ms) | 0.83 | 0.44 | 281 ms (270 ms) | 340 ms (610 ms) | 0.83 | 10.7 / 54.8 | 10.7 / 54.6 |
| AAC-LC | 465 ms (465 ms) | 575 ms (900 ms) | 0.81 | 0.52 | 465 ms (465 ms) | 573 ms (900 ms) | 0.81 | 2.9 / 51.8 | 2.9 / 51.6 |
| HE-AAC stereo | 905 ms (910 ms) | 1.19 s (1.39 s) | 0.76 | 0.65 | 906 ms (910 ms) | 1.19 s (1.39 s) | 0.76 | 3.2 / 51.8 | 3.2 / 51.8 |
| HE-AAC mono | 458 ms (460 ms) | 787 ms (955 ms) | 0.58 | 0.48 | 459 ms (460 ms) | 787 ms (960 ms) | 0.58 | 3.2 / 52.3 | 3.2 / 52.1 |
| HE-AACv2 | 1.22 s (1.23 s) | 1.13 s (1.32 s) | **1.09** | 0.93 | 1.22 s (1.23 s) | 1.13 s (1.32 s) | **1.08** | 3.3 / 52.1 | 3.3 / 52.2 |
| HE-AACv2, tone then silence | 1.03 s (1.04 s) | 7.92 s (8.29 s) | 0.13 | 0.13 | 1.04 s (1.04 s) | 7.92 s (8.29 s) | 0.13 | 3.2 / 52.2 | 3.2 / 52.1 |
| AC-3 5.1 | 714 ms (700 ms) | 800 ms (1.00 s) | 0.89 | 0.70 | 216 ms (830 ms) | 800 ms (995 ms) | 0.27 | 2.0 / 53.2 | 7.2 / 53.0 |
| E-AC-3 5.1 | 708 ms (700 ms) | 798 ms (990 ms) | 0.89 | 0.71 | 215 ms (830 ms) | 797 ms (995 ms) | 0.27 | 2.0 / 53.1 | 7.4 / 53.2 |
| DTS core 5.1 | 1.01 s (990 ms) | 1.06 s (1.59 s) | 0.95 | 0.62 | 1.01 s (990 ms) | 1.07 s (1.59 s) | 0.95 | 1.9 / 55.4 | 1.9 / 55.3 |
| Opus mono | 531 ms (545 ms) | 635 ms (980 ms) | 0.84 | 0.56 | 540 ms (570 ms) | 636 ms (980 ms) | 0.85 | 1.9 / 52.4 | 2.0 / 52.5 |
| Opus stereo | 1.00 s (1.04 s) | 1.11 s (1.47 s) | 0.90 | 0.71 | 1.01 s (1.06 s) | 1.11 s (1.47 s) | 0.91 | 2.3 / 52.5 | 2.4 / 52.6 |
| Opus 5.1 | 3.16 s (3.29 s) | 3.04 s (3.50 s) | **1.04** | 0.94 | 1.02 s (3.56 s) | 3.03 s (3.50 s) | 0.34 | 4.0 / 53.5 | 5.6 / 53.4 |
| Vorbis | 469 ms (460 ms) | 548 ms (850 ms) | 0.86 | 0.54 | 181 ms (630 ms) | 550 ms (850 ms) | 0.33 | 2.7 / 53.0 | 7.3 / 53.0 |
| WavPack | 884 ms (870 ms) | 1.10 s (1.21 s) | 0.80 | 0.72 | 252 ms (965 ms) | 454 ms (1.26 s) | 0.55 | 1.8 / 52.0 | 5.3 / 52.7 |
| PCM (WAV) | 73 ms (60 ms) | 176 ms (270 ms) | 0.41 | 0.22 | 72 ms (60 ms) | 178 ms (270 ms) | 0.41 | 2.0 / 53.1 | 2.0 / 52.9 |
| Convert to ALAC | 2.53 s (2.51 s) | 1.71 s (2.30 s) | **1.48** | **1.09** | 916 ms (2.81 s) | 1.71 s (2.33 s) | 0.54 | 4.3 / 53.2 | 16.2 / 53.4 |
| Convert to E-AC-3 | 2.57 s (2.55 s) | 1.28 s (2.36 s) | **2.00** | **1.08** | 982 ms (3.01 s) | 1.29 s (2.45 s) | 0.76 | 5.6 / 55.5 | 16.7 / 55.7 |
| Convert to AC-3 | 2.57 s (2.56 s) | 1.29 s (2.37 s) | **2.00** | **1.08** | 983 ms (3.02 s) | 1.29 s (2.46 s) | 0.76 | 5.6 / 53.4 | 19.1 / 53.9 |
| Convert to MP3 | 5.44 s (5.40 s) | 6.58 s (7.41 s) | 0.83 | 0.73 | 2.13 s (6.26 s) | 6.58 s (7.43 s) | 0.32 | 6.7 / 53.1 | 16.3 / 53.4 |
| Downmix 5.1 to stereo ALAC | 2.25 s (2.23 s) | 1.03 s (2.07 s) | **2.17** | **1.08** | 899 ms (2.61 s) | 1.04 s (2.15 s) | 0.87 | 4.1 / 53.2 | 15.8 / 53.6 |
| Loudness, FLAC | 1.46 s (1.44 s) | 12.85 s (13.69 s) | 0.11 | 0.11 | 1.05 s (1.46 s) | 12.89 s (13.78 s) | 0.08 | 4.1 / 94.7 | 14.1 / 95.1 |
| Loudness, AC-3 | 2.37 s (2.35 s) | 33.21 s (34.16 s) | 0.07 | 0.07 | 1.77 s (2.42 s) | 33.19 s (34.13 s) | 0.05 | 3.7 / 184.4 | 10.4 / 184.5 |
| Silence, FLAC | 342 ms (330 ms) | 523 ms (770 ms) | 0.65 | 0.43 | 132 ms (450 ms) | 293 ms (800 ms) | 0.45 | 3.9 / 52.2 | 11.6 / 52.4 |
| Silence, AC-3 | 663 ms (650 ms) | 798 ms (1.34 s) | 0.83 | 0.49 | 661 ms (680 ms) | 800 ms (1.34 s) | 0.83 | 3.1 / 53.0 | 6.7 / 53.1 |
| Resample 44.1 to 48 kHz | 912 ms (900 ms) | 383 ms (540 ms) | **2.38** | **1.67** | 913 ms (895 ms) | 383 ms (540 ms) | **2.39** | 2.7 / 49.8 | 2.7 / 49.9 |
| Resample, ffmpeg `filter_size=128` | 910 ms (890 ms) | 1.02 s (1.19 s) | 0.89 | 0.75 | 912 ms (895 ms) | 1.02 s (1.20 s) | 0.89 | 2.7 / 50.1 | 2.7 / 49.9 |
| Probe, Matroska | 2.0 ms (<10 ms) | 90 ms (80 ms) | 0.02 | – | 2.0 ms (<10 ms) | 90 ms (80 ms) | 0.02 | 3.0 / 56.7 | 3.0 / 56.7 |
| Probe, MP4 | 2.3 ms (<10 ms) | 92 ms (80 ms) | 0.03 | – | 2.3 ms (<10 ms) | 92 ms (80 ms) | 0.03 | 3.0 / 57.5 | 3.0 / 57.5 |
| Probe, MPEG-TS | 3.9 ms (<10 ms) | 94 ms (80 ms) | 0.04 | – | 3.9 ms (<10 ms) | 94 ms (80 ms) | 0.04 | 3.1 / 58.9 | 3.1 / 58.9 |
| Keyframes, Matroska | 2.1 ms (<10 ms) | 182 ms (160 ms) | 0.01 | – | 2.1 ms (<10 ms) | 182 ms (160 ms) | 0.01 | 3.0 / 56.8 | 3.0 / 56.8 |
| Keyframes, MP4 | 2.9 ms (<10 ms) | 188 ms (165 ms) | 0.02 | – | 2.9 ms (<10 ms) | 188 ms (165 ms) | 0.02 | 3.4 / 57.7 | 3.4 / 57.7 |
| Keyframes, MPEG-TS | 87 ms (70 ms) | 205 ms (180 ms) | 0.43 | 0.39 | 87 ms (70 ms) | 205 ms (180 ms) | 0.43 | 3.1 / 59.3 | 3.1 / 59.3 |
| Remux to MPEG-TS | 216 ms (200 ms) | 272 ms (360 ms) | 0.79 | 0.56 | 126 ms (180 ms) | 273 ms (360 ms) | 0.46 | 7.4 / 59.8 | 14.5 / 59.5 |
| Remux to fMP4 | 172 ms (160 ms) | 266 ms (330 ms) | 0.64 | 0.48 | 96 ms (160 ms) | 265 ms (330 ms) | 0.36 | 7.2 / 55.7 | 13.9 / 55.9 |
| Remux audio alone to MPEG-TS | 31 ms (20 ms) | 153 ms (190 ms) | 0.20 | 0.11 | 31 ms (20 ms) | 153 ms (190 ms) | 0.20 | 3.2 / 53.2 | 3.2 / 53.2 |

## x86-64 with AVX-512, Linux, ffmpeg 7.0.2

| Row | Pieria, 1 thread | ffmpeg, 1 thread | Wall ratio | CPU ratio | Pieria, default | ffmpeg, default | Wall ratio | Peak MiB, 1 thread | Peak MiB, default |
|---|---|---|---|---|---|---|---|---|---|
| FLAC (ffmpeg's encoder) | 87 ms (80 ms) | 160 ms (220 ms) | 0.55 | 0.36 | 23 ms (100 ms) | 46 ms (330 ms) | 0.50 | 3.1 / 14.6 | 5.2 / 16.9 |
| FLAC (libFLAC) | 87 ms (80 ms) | 152 ms (210 ms) | 0.58 | 0.38 | 23 ms (100 ms) | 45 ms (290 ms) | 0.52 | 3.1 / 14.5 | 5.4 / 16.8 |
| ALAC | 308 ms (300 ms) | 425 ms (460 ms) | 0.72 | 0.65 | 77 ms (310 ms) | 66 ms (650 ms) | **1.17** | 1.8 / 14.1 | 4.1 / 18.3 |
| MP3 | 127 ms (120 ms) | 141 ms (230 ms) | 0.90 | 0.52 | 127 ms (120 ms) | 141 ms (230 ms) | 0.90 | 8.6 / 14.9 | 8.6 / 15.0 |
| MP2 | 74 ms (70 ms) | 92 ms (180 ms) | 0.81 | 0.39 | 75 ms (70 ms) | 90 ms (180 ms) | 0.84 | 10.8 / 14.8 | 10.8 / 14.8 |
| AAC-LC | 130 ms (130 ms) | 121 ms (230 ms) | **1.08** | 0.57 | 130 ms (130 ms) | 121 ms (230 ms) | **1.08** | 2.8 / 15.7 | 2.8 / 15.7 |
| HE-AAC stereo | 215 ms (210 ms) | 173 ms (230 ms) | **1.24** | 0.91 | 213 ms (210 ms) | 171 ms (230 ms) | **1.24** | 3.1 / 15.7 | 3.1 / 15.7 |
| HE-AAC mono | 107 ms (100 ms) | 107 ms (160 ms) | **1.00** | 0.62 | 106 ms (100 ms) | 107 ms (160 ms) | 0.99 | 3.1 / 16.1 | 3.1 / 16.1 |
| HE-AACv2 | 290 ms (290 ms) | 175 ms (235 ms) | **1.66** | **1.23** | 290 ms (290 ms) | 175 ms (230 ms) | **1.66** | 3.1 / 16.3 | 3.1 / 16.0 |
| HE-AACv2, tone then silence | 245 ms (240 ms) | 149 ms (200 ms) | **1.65** | **1.20** | 246 ms (240 ms) | 149 ms (200 ms) | **1.65** | 3.2 / 15.9 | 3.1 / 15.9 |
| AC-3 5.1 | 181 ms (175 ms) | 147 ms (220 ms) | **1.23** | 0.80 | 47 ms (200 ms) | 146 ms (215 ms) | 0.32 | 2.0 / 15.5 | 5.9 / 15.4 |
| E-AC-3 5.1 | 178 ms (170 ms) | 145 ms (210 ms) | **1.23** | 0.81 | 46 ms (200 ms) | 144 ms (210 ms) | 0.32 | 2.0 / 15.5 | 5.9 / 15.7 |
| DTS core 5.1 | 251 ms (240 ms) | 251 ms (430 ms) | 1.00 | 0.56 | 253 ms (240 ms) | 250 ms (430 ms) | **1.01** | 1.9 / 15.2 | 2.0 / 15.4 |
| Opus mono | 143 ms (140 ms) | 161 ms (275 ms) | 0.89 | 0.51 | 142 ms (140 ms) | 162 ms (280 ms) | 0.87 | 1.9 / 14.9 | 2.0 / 15.0 |
| Opus stereo | 283 ms (290 ms) | 309 ms (430 ms) | 0.92 | 0.67 | 281 ms (290 ms) | 307 ms (430 ms) | 0.92 | 2.2 / 14.8 | 2.4 / 14.9 |
| Opus 5.1 | 842 ms (885 ms) | 795 ms (940 ms) | **1.06** | 0.94 | 266 ms (900 ms) | 799 ms (950 ms) | 0.33 | 3.9 / 15.8 | 4.9 / 15.8 |
| Vorbis | 115 ms (110 ms) | 114 ms (210 ms) | **1.01** | 0.52 | 30 ms (130 ms) | 116 ms (220 ms) | 0.26 | 2.8 / 15.0 | 4.5 / 15.1 |
| WavPack | 322 ms (310 ms) | 367 ms (400 ms) | 0.88 | 0.78 | 87 ms (360 ms) | 61 ms (600 ms) | **1.43** | 1.8 / 14.1 | 4.0 / 16.8 |
| PCM (WAV) | 19 ms (10 ms) | 23 ms (40 ms) | 0.82 | – | 19 ms (10 ms) | 23 ms (40 ms) | 0.80 | 2.0 / 14.9 | 2.0 / 14.9 |
| Convert to ALAC | 554 ms (540 ms) | 537 ms (755 ms) | **1.03** | 0.72 | 138 ms (810 ms) | 540 ms (805 ms) | 0.25 | 3.8 / 15.1 | 15.1 / 17.9 |
| Convert to E-AC-3 | 703 ms (690 ms) | 517 ms (970 ms) | **1.36** | 0.71 | 147 ms (1.06 s) | 531 ms (1.05 s) | 0.28 | 4.8 / 15.6 | 16.2 / 18.1 |
| Convert to AC-3 | 710 ms (700 ms) | 513 ms (970 ms) | **1.38** | 0.72 | 147 ms (1.07 s) | 512 ms (1.03 s) | 0.29 | 4.8 / 15.5 | 16.2 / 18.1 |
| Convert to MP3 | 1.35 s (1.33 s) | 2.08 s (2.33 s) | 0.65 | 0.57 | 516 ms (1.99 s) | 2.08 s (2.42 s) | 0.25 | 5.9 / 15.4 | 14.3 / 18.1 |
| Downmix 5.1 to stereo ALAC | 527 ms (520 ms) | 332 ms (760 ms) | **1.59** | 0.68 | 150 ms (710 ms) | 348 ms (860 ms) | 0.43 | 3.6 / 15.1 | 14.5 / 17.9 |
| Loudness, FLAC | 397 ms (390 ms) | 3.48 s (3.71 s) | 0.11 | 0.10 | 349 ms (490 ms) | 3.49 s (3.83 s) | 0.10 | 3.5 / 62.6 | 11.0 / 65.0 |
| Loudness, AC-3 | 699 ms (690 ms) | 6.78 s (7.19 s) | 0.10 | 0.10 | 538 ms (700 ms) | 6.77 s (7.17 s) | 0.08 | 3.1 / 160.4 | 7.5 / 160.4 |
| Silence, FLAC | 88 ms (80 ms) | 160 ms (240 ms) | 0.55 | 0.33 | 20 ms (140 ms) | 48 ms (365 ms) | 0.43 | 3.1 / 14.1 | 8.4 / 16.6 |
| Silence, AC-3 | 170 ms (160 ms) | 147 ms (300 ms) | **1.15** | 0.53 | 171 ms (170 ms) | 148 ms (300 ms) | **1.16** | 2.4 / 15.2 | 3.8 / 15.3 |
| Resample 44.1 to 48 kHz | 102 ms (90 ms) | 53 ms (80 ms) | **1.92** | **1.12** | 102 ms (90 ms) | 53 ms (85 ms) | **1.94** | 2.2 / 15.2 | 2.2 / 15.4 |
| Resample, ffmpeg `filter_size=128` | 103 ms (90 ms) | 145 ms (180 ms) | 0.71 | 0.50 | 103 ms (90 ms) | 150 ms (180 ms) | 0.68 | 2.2 / 15.4 | 2.2 / 15.6 |
| Probe, Matroska | 0.6 ms (<10 ms) | 4.0 ms (<10 ms) | 0.15 | – | 0.6 ms (<10 ms) | 4.0 ms (<10 ms) | 0.15 | 2.4 / 18.8 | 2.4 / 18.8 |
| Probe, MP4 | 0.7 ms (<10 ms) | 4.8 ms (<10 ms) | 0.14 | – | 0.7 ms (<10 ms) | 4.8 ms (<10 ms) | 0.14 | 2.3 / 19.5 | 2.3 / 19.5 |
| Keyframes, Matroska | 0.6 ms (<10 ms) | 9.2 ms (<10 ms) | 0.07 | – | 0.6 ms (<10 ms) | 9.2 ms (<10 ms) | 0.07 | 2.4 / 18.9 | 2.4 / 18.9 |
| Keyframes, MP4 | 1.0 ms (<10 ms) | 10 ms (<10 ms) | 0.10 | – | 1.0 ms (<10 ms) | 10 ms (<10 ms) | 0.10 | 2.7 / 19.6 | 2.7 / 19.6 |
| Remux to MPEG-TS | 65 ms (50 ms) | 66 ms (90 ms) | 0.98 | 0.56 | 37 ms (40 ms) | 66 ms (90 ms) | 0.57 | 7.1 / 19.9 | 12.2 / 19.8 |
| Remux to fMP4 | 54 ms (40 ms) | 73 ms (90 ms) | 0.74 | 0.44 | 28 ms (30 ms) | 73 ms (90 ms) | 0.39 | 6.9 / 21.3 | 11.7 / 21.2 |
| Remux audio alone to MPEG-TS | 9.5 ms (<10 ms) | 30 ms (30 ms) | 0.32 | – | 9.8 ms (<10 ms) | 31 ms (30 ms) | 0.32 | 2.6 / 15.1 | 2.6 / 15.0 |

## Where Pieria is slower or heavier

Every row above 1, with the same ratio in `2026-12-07-matrix.md` ("not run": the desktop had no
column then; "new row": the row wasn't in it). Ratios of 1.00 and 1.01 (HE-AAC mono, 107 ms
on both sides; DTS at the defaults, 253 ms against 250 ms; Vorbis on one thread, 115 ms
against 114 ms, all on the AVX-512 machine) are level within the runs' spread.

**One thread each, by wall time:**

| Row | Machine | Now | 2026-12-07 |
|---|---|---|---|
| AAC-LC | AVX-512 x86-64 | 1.08 | 2.69 |
| HE-AAC stereo | AVX-512 x86-64 | 1.24 | 2.55 |
| HE-AAC mono | AVX-512 x86-64 | 1.00 | 1.59 |
| HE-AACv2 | arm64 desktop | 1.23 | not run |
| HE-AACv2 | Low-power x86-64 | 1.09 | new row |
| HE-AACv2 | AVX-512 x86-64 | 1.66 | new row |
| HE-AACv2, tone then silence | arm64 desktop | 1.13 | not run |
| HE-AACv2, tone then silence | AVX-512 x86-64 | 1.65 | new row |
| AC-3 5.1 | AVX-512 x86-64 | 1.23 | 1.34 |
| E-AC-3 5.1 | AVX-512 x86-64 | 1.23 | 1.33 |
| Opus 5.1 | Low-power x86-64 | 1.04 | 1.00 |
| Opus 5.1 | AVX-512 x86-64 | 1.06 | 1.15 |
| Vorbis | AVX-512 x86-64 | 1.01 | 1.48 |
| Convert to ALAC | Low-power x86-64 | 1.48 | 1.60 |
| Convert to ALAC | AVX-512 x86-64 | 1.03 | 1.61 |
| Convert to E-AC-3 | Low-power x86-64 | 2.00 | 2.23 |
| Convert to E-AC-3 | AVX-512 x86-64 | 1.36 | 1.42 |
| Convert to AC-3 | Low-power x86-64 | 2.00 | 2.39 |
| Convert to AC-3 | AVX-512 x86-64 | 1.38 | 1.63 |
| Downmix 5.1 to stereo ALAC | Low-power x86-64 | 2.17 | 2.22 |
| Downmix 5.1 to stereo ALAC | AVX-512 x86-64 | 1.59 | 2.18 |
| Silence, AC-3 | AVX-512 x86-64 | 1.15 | 1.31 |
| Resample 44.1 to 48 kHz | arm64 desktop | 1.36 | not run |
| Resample 44.1 to 48 kHz | Low-power x86-64 | 2.38 | 2.39 |
| Resample 44.1 to 48 kHz | AVX-512 x86-64 | 1.92 | 1.96 |

**One thread each, by processor time:**

| Row | Machine | Now | 2026-12-07 |
|---|---|---|---|
| HE-AACv2 | AVX-512 x86-64 | 1.23 | new row |
| HE-AACv2, tone then silence | AVX-512 x86-64 | 1.20 | new row |
| Convert to ALAC | Low-power x86-64 | 1.09 | 1.18 |
| Convert to E-AC-3 | Low-power x86-64 | 1.08 | 1.20 |
| Convert to AC-3 | Low-power x86-64 | 1.08 | 1.28 |
| Downmix 5.1 to stereo ALAC | Low-power x86-64 | 1.08 | 1.10 |
| Resample 44.1 to 48 kHz | Low-power x86-64 | 1.67 | 1.66 |
| Resample 44.1 to 48 kHz | AVX-512 x86-64 | 1.12 | 1.00 |

**Defaults, by wall time:**

| Row | Machine | Now | 2026-12-07 |
|---|---|---|---|
| ALAC | AVX-512 x86-64 | 1.17 | 4.57 |
| AAC-LC | AVX-512 x86-64 | 1.08 | 2.70 |
| HE-AAC stereo | AVX-512 x86-64 | 1.24 | 2.50 |
| HE-AACv2 | arm64 desktop | 1.21 | not run |
| HE-AACv2 | Low-power x86-64 | 1.08 | new row |
| HE-AACv2 | AVX-512 x86-64 | 1.66 | new row |
| HE-AACv2, tone then silence | arm64 desktop | 1.11 | not run |
| HE-AACv2, tone then silence | AVX-512 x86-64 | 1.65 | new row |
| DTS core 5.1 | AVX-512 x86-64 | 1.01 | 1.10 |
| WavPack | arm64 desktop | 1.35 | not run |
| WavPack | AVX-512 x86-64 | 1.43 | 5.55 |
| Silence, AC-3 | AVX-512 x86-64 | 1.16 | 1.32 |
| Resample 44.1 to 48 kHz | arm64 desktop | 1.36 | not run |
| Resample 44.1 to 48 kHz | Low-power x86-64 | 2.39 | 2.38 |
| Resample 44.1 to 48 kHz | AVX-512 x86-64 | 1.94 | 1.94 |

**Heavier: peak memory, one thread each:**

No row.

**Heavier: peak memory, defaults:**

No row.

Pieria's peak memory is below ffmpeg's in every row, on all three machines and in both pairs: at
most 19.1 MiB (AC-3 conversion at its default on the low-power machine, against ffmpeg's 53.9),
and at most 16.2 MiB against ffmpeg's 18.1 on the AVX-512 machine, where `free()` now gives the
conversions 8 threads.

## What changed since 2026-12-07

- **Closed:** AAC-LC and HE-AAC stereo on the low-power machine (1.44 and 1.18 then, 0.81 and
  0.76 now), Vorbis there on one thread (1.20, now 0.86), HE-AAC mono and DTS on one thread on
  the AVX-512 machine (1.59 and 1.11, now level), silence on FLAC at the defaults there (1.76,
  now 0.43), and ALAC and WavPack decoding at the defaults on the low-power machine (2.00 and
  1.66, now 0.64 and 0.55), since their examples decode frames on several threads.
- **Narrowed:** AAC-LC and HE-AAC stereo on the AVX-512 machine (2.69 and 2.55, now 1.08 and
  1.24), ALAC and WavPack at its defaults (4.57 and 5.55, now 1.17 and 1.43: ffmpeg spreads them
  over 16 processors, the examples over 4), the conversions and downmix on one thread, AC-3,
  E-AC-3, Opus 5.1 and silence on AC-3 there.
- **Not changed:** resampling against ffmpeg's default `aresample` (2.38 and 1.92 on one
  thread, and 1.36 on the desktop); against `filter_size=128`, the quality `docs/decisions/resampling.md` compares at,
  Pieria is faster on all three machines (0.89, 0.71, 0.50).
- **Slightly worse:** Opus 5.1 on one thread on the low-power machine, 3.05 s then and 3.16 s
  now against ffmpeg's 3.04 s.

## What the rows point at

- **HE-AACv2 is the largest gap left:** 1.66 times ffmpeg's wall time and 1.23 times its
  processor time on the AVX-512 machine; 1.09 times its wall time on the low-power machine and
  1.23 on the desktop, where Pieria's processor time is below ffmpeg's.
  The decoder has no thread option, so the defaults don't help. On the tone then silence,
  ffmpeg's own decoder takes 7.9 s on the low-power machine against Pieria's 1.0 s; elsewhere
  Pieria is behind on it too.
- **The conversions on one thread** still lose on both x86-64 machines because
  `-threads 1` leaves ffmpeg decoding, encoding and writing on separate threads, while
  `pieria convert --threads 1` does all three on one: by processor time Pieria is within 1.09
  of ffmpeg on the low-power machine and below it on the others. At the defaults every
  conversion and the downmix is faster than ffmpeg, 0.21 to 0.87.
- **Frame-parallel decoders at the defaults** (ALAC, WavPack) are faster than ffmpeg on the
  4-core machine and behind it on the desktop and the 16-processor machine, where the examples
  stop at 4 threads (`Threads::default()`) and ffmpeg uses every processor. The jobs that
  decode them take `free()` instead.
- **AC-3 and E-AC-3 on one thread** remain 1.23 on the AVX-512 machine, and ahead
  elsewhere (0.89 and 0.90); at the defaults they take a quarter to a third of ffmpeg's time
  everywhere.
