# Interlaced H.264 on the processor, 2027-01-01

A whole 1080i job took a fifth longer than ffmpeg's on a four-core x86-64 machine without AVX,
and the decoder was why: an MBAFF stream took it 1.56 times ffmpeg's wall time, where the same
pictures coded progressively took 1.10. Four changes take MBAFF to 1.31 and the job from 1.20 to
1.09. Field pictures were never behind. Every byte written is the same. The speed rule
(`docs/decisions/speed-and-memory.md`) isn't met for MBAFF frames; what is left is below.

## Method

- **Streams.** 24 s of Tears of Steel (Blender Foundation, CC BY 3.0) scaled to 1920x1080 and
  woven to 25 interlaced frames a second. MBAFF: coded by libx264 (`-preset fast -b:v 12M
  -flags +ilme+ildct`), 600 frames at 12.4 Mbit/s, CABAC. Progressive: the same stream
  deinterlaced by ffmpeg's `bwdif` and coded again at the same rate, 600 frames. Field
  pictures: no encoder at hand writes them, so the crate's `fields` example made 288 field
  pairs from CAVLC encodes of each field of the first 300 frames, as it makes the crate's test
  streams, at 5 Mbit/s; their samples are not the source's, as a field's coefficients are
  scanned otherwise.
- **Machine.** x86-64, 4 cores without hardware threads, SSE4.2 at most, ffmpeg n9.1, Pieria
  built for glibc in the `rust:1.99-slim-trixie` container.
- The command is `pieria gpu-decode IN -o /dev/null --api cpu` beside `ffmpeg -i IN -map
  0:v:0 -f rawvideo /dev/null` at default threads, seven rounds, the order moved on by one each
  round. The decoder alone decodes an Annex B stream with the crate and drops the frames,
  beside `ffmpeg -f null`. The job is `pieria transcode` to six-second segments of H.264 at
  720 rows and 3 Mbit/s beside ffmpeg with libx264 `veryfast`, three rounds, without
  deinterlacing.
- Cycles and instructions are the processor's own user-mode counts. Before is the commit
  before the two changes.

## Where the time went

One thread, MBAFF beside the same pictures coded progressively, in seconds by part from 49,000
and 31,500 samples:

| | MBAFF | Progressive |
|---|---:|---:|
| Residual blocks' bins | 3.42 | 3.01 |
| Deblocking | 3.24 | 1.06 |
| Motion: vectors, references, direct prediction | 2.28 | 1.17 |
| Macroblock syntax | 1.66 | 1.22 |
| Inter prediction outside its filters | 1.52 | 1.02 |
| Its filters | 1.49 | 1.28 |
| Intra prediction and transforms | 1.39 | 1.46 |
| Finding neighbours between pairs (table 6-4) | 1.08 | |
| All | 16.29 | 10.41 |

ffmpeg on one thread takes 8.57 s for the MBAFF stream and 7.52 s for the progressive one: a
second more, where Pieria took six.

The deblocking filter went through every macroblock of an MBAFF frame edge by edge, working
out one edge's strengths at a time and its thresholds anew each time, as a frame's macroblocks
did before `2026-12-26-h264-cpu-small-steps.md`. And a pair's macroblocks were read and
reconstructed by turns, which a frame's no longer are (`2026-12-29-h264-cpu-batches.md`).

## What changed

- **The filter takes an MBAFF frame's macroblock as a frame's where its edges lie alike**
  (`deblock/mbaff.rs`). Its inner edges are on its own lines, a field macroblock's every other
  line of its pair. So are its left edge beside a pair of its own kind and a frame macroblock's
  top edge under a frame macroblock: the macroblock across is the one beside it in the grid.
  The strengths of all of these come from the one pass a frame's macroblocks take, the
  thresholds from the table by QP, and an edge with nothing to filter costs one comparison.
  The edges between frame and field macroblocks keep their own way, line by line or field by
  field.
- **An MBAFF frame's macroblocks wait in batches** (`slice/pairs.rs`, `slice/batch.rs`): up to
  32 are read, a pair row at most, then reconstructed in the order they were read, each as
  the kind it was read as.

## Before and after

The decoder alone on the MBAFF stream:

| | Wall, s | Cycles, G | Instructions, G |
|---|---:|---:|---:|
| One thread, before | 16.28 | 46.7 | 85.2 |
| One thread, the filter | 15.24 | 43.7 | 78.2 |
| One thread, both | 14.29 | 41.0 | 75.6 |
| One thread, ffmpeg | 8.57 | 24.6 | 38.2 |
| Default threads, before | 4.93 | 52.0 | 85.5 |
| Default threads, the filter | 4.64 | 49.6 | 78.5 |
| Default threads, both | 4.20 | 44.8 | 75.9 |
| Default threads, ffmpeg to `null` | 2.78 | 27.3 | 39.6 |

The command, with peak memory:

| | Wall, s | To ffmpeg | Processor, s | Peak, MiB |
|---|---:|---:|---:|---:|
| MBAFF, ffmpeg | 3.18 | | 11.57 | 163 |
| MBAFF, before | 4.95 | 1.56 | 18.97 | 88 |
| MBAFF, after | 4.23 | 1.33 | 16.35 | 87 |

The job, 1080i to 720 rows with the fields left woven, and the progressive stream for
comparison:

| | ffmpeg | Before | After |
|---|---:|---:|---:|
| 1080i MBAFF to 720 rows | 8.84 s | 10.60 s (1.20) | 9.80 s (1.11) |
| 1080p to 720 rows | 8.53 s | 8.57 s (1.00) | 8.65 s (1.01) |

Peak memory in the jobs is 143 to 145 MiB before and after, against ffmpeg's 294 to 296.

**Field pictures.** The decoder alone takes 1.00 s for the field-picture stream at default
threads, before and after, against ffmpeg's 1.09 s to `rawvideo` and 0.87 s to `null`, and 3.27
s on one thread against 2.44. The command takes 1.06 s in 63 MiB; ffmpeg reading the same
stream from MP4 writes every frame twice and takes 1.35 s, so that pair isn't like for like.
Nothing in field pictures was slower than in frames: they go the frame's way throughout, with
every other line.

The other streams are where they were: the decoder alone takes 3.08 s against 3.13 for the
progressive stream and 1.86 against 1.91 for the 8-bit clip of `2027-01-01-h264-cpu-ahead.md`.

`gpu-decode` writes the same bytes as before for the MBAFF stream and the field-picture one,
and for the MBAFF stream the bytes ffmpeg writes as NV12. The decoder's frames and counts are
the same as before on 1, 3 and 5 threads for 3,238 streams: 1,084 whole ones, the MBAFF and
field-picture streams of the H.264 conformance set among them, and 2,154 copies with bits
flipped or bytes cut out, 398 of them of interlaced streams.

## By kind of pair

After the two changes above, cycles a macroblock on one thread by the kind of its pair and of the
pairs to its left and above, with those of the progressive stream's macroblocks (reading with
its vectors, reconstruction, the filter; a build that reads the processor's count around each):

| | Share | Reading | Reconstruction | Filter |
|---|---:|---:|---:|---:|
| Frame pair among its kind, coded | 33.7 % | 3,752 | 1,892 | 662 |
| Frame pair among its kind, skipped | 20.8 % | 1,003 | 832 | 245 |
| Field pair among its kind, coded | 36.0 % | 3,450 | 2,174 | 922 |
| Field pair among its kind, skipped | 5.3 % | 1,086 | 1,261 | 534 |
| Beside a pair of the other kind | 4.2 % | 4,784 | 2,387 | 2,160 |
| All | | 2,973 | 1,760 | 725 |
| Progressive stream, all | | 2,222 | 1,495 | 420 |

Pairs beside the other kind are 4 % of the macroblocks, so what they cost matters little; the
96 % among their own kind cost more than a frame's macroblocks in every part. Two more changes
followed from that:

- **Neighbours by a fixed step** (`picture/plain.rs`). Among pairs of its own kind a
  macroblock's neighbours are one case each of table 6-4: the macroblock to the left, and the
  one above a row up in the grid among frame pairs and two among field pairs, with none above
  to the right of a frame pair's bottom macroblock. Nothing is searched for or kept there.
- **A field macroblock's top edge under its own parity** filtered as a frame's, its strengths
  from the one pass.

With those the decoder alone takes 4.11 s at default threads (4.20 before them) and 13.84 s on
one thread (14.05), with 72.6 G instructions (75.9). The command takes 4.13 s, 1.31 of ffmpeg's
3.16, and the job 9.66 s, 1.09 of ffmpeg's 8.84. A build with its assertions on, which compares
every fixed step with the search, decodes 623 interlaced and conformance streams and the 1080i
stream without one failing, and the frames are the same as before for the 3,238 streams.

## What is left

MBAFF takes 1.31 times ffmpeg's wall time and the 1080i job 1.09 times. On one thread it is
1.61 times ffmpeg's cycles where every other stream measured is 1.34 to 1.45 times (two
progressive films, the progressive stream here, field pictures), so two things are left:

- **What MBAFF alone costs,** 3.4 s of 13.8 on one thread over the same pictures coded
  progressively, where ffmpeg pays 1.0 s: vectors, references and direct prediction 1.0 s more,
  the filter 0.6 s more, macroblock syntax and inter prediction's setup 0.4 s more each, and 0.4
  s still in finding neighbours. Part of it is the stream's own: a field macroblock has twice
  the references to choose from, and reads an index where a frame macroblock reads none. None
  of the rest is one function.
- **What every stream costs,** about 1.4 times ffmpeg's cycles. Were MBAFF no dearer than
  progressive, it would still take about 1.1 times ffmpeg's wall time, as the progressive stream
  does at this rate.

Not measured: MBAFF at lower rates, CAVLC MBAFF, PAFF with CABAC (no encoder at hand), 10 bits,
aarch64, and deinterlacing on top, which another change adds.
