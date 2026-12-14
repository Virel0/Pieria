# H.264 decoding on the processor: MBAFF neighbour lookups, 2026-12-14

A speed step for `pieria-h264` (`docs/decisions/h264-cpu-decoder.md`): the neighbour lookups of
MBAFF frames (table 6-4) made cheaper, with every picture the same.

## Where the time went

Sampled on one thread on aarch64, 1080i MBAFF spent about a tenth of its time finding neighbours:
`neighbours::locate` and the lookups around it. Counted, the 120 frames made 38.3 million
lookups by table 6-4: 13.0 million from intra prediction asking, line by line, whether the
samples left of a block were there; 8.6 million for `mbAddrA` and `mbAddrB` (CABAC's contexts,
`mb_skip_flag`, `coded_block_pattern`, the DC blocks' flags); 14.7 million for luma blocks and
2.0 million for chroma blocks outside the macroblock (vector prediction, `mvd`, `ref_idx`,
`coded_block_flag`). A macroblock asks for the same few places many times: left of each row of
blocks, above, above right, above left.

## What changed

- Without constrained intra prediction, every line left of a macroblock lies in the pair left
  of it, so all of them are there or none is: one lookup answers for the lines.
- Each answer about a place outside the macroblock is kept while the macroblock is decoded, and
  set aside when a pair's kind is set or a picture starts. 10.6 million lookups by table 6-4
  were left.

Tried and left out: working out every neighbour of both macroblocks of a pair when its kind is
set (about 5 % more instructions than before, as most of them were never asked for); keeping
the macroblock's column and row rather than dividing (no gain); testing in line, before the
call, whether a block is in the macroblock itself (more instructions, no gain).

## Method

The four streams of `2026-12-14-h264-cpu-deblock.md`, made the same way locally and not
committed: 720p Main CAVLC and 1080p High (240 frames of `testsrc2` with noise at 24 frames a
second), 1080i MBAFF (120 frames, 30 a second, x264 interlaced with CABAC and B-frames) and
1080i fields (120 frames crafted by the `fields` example). Pieria ran as `pieria decode IN -o
/dev/null`, on one thread, at its default and on 16 threads; ffmpeg as `ffmpeg -i IN -f rawvideo
-pix_fmt yuv420p -y /dev/null`, with and without `-threads 1`. Commands in turn, six times each,
the first not counted: medians of wall and processor time, the largest peak memory. "Before" is
`main` at 314d6f7.

- aarch64, 16 cores, ffmpeg 9.0.2, under other load (load average 4 to 8); Pieria's default
  there is 4 threads.
- x86-64, 4 cores without hardware threads (SSE4.2 at most), ffmpeg 9.1, otherwise idle;
  Pieria's default there is 4 threads (static musl build, SSE2).

## One thread

| | 720p Main CAVLC | 1080p High | 1080i MBAFF | 1080i fields |
|---|---|---|---|---|
| aarch64, before | 863 ms | 3,613 ms | 1,580 ms | 1,033 ms |
| aarch64, after | 868 ms | 3,611 ms | 1,530 ms | 1,044 ms |
| x86-64, before | 3,471 ms | 11,565 ms | 5,411 ms | 4,002 ms |
| x86-64, after | 3,498 ms | 11,604 ms | 5,095 ms | 4,040 ms |

Wall time. MBAFF 3 % faster on aarch64 and 6 % on x86-64; the other streams don't use the
changed code and moved within the runs' spread (1 %). Counted on aarch64, 1080i MBAFF retired
24.1 G instructions against 24.9 G, in 5.62 G cycles against 5.85 G.

## Against ffmpeg, 1080i MBAFF

| | aarch64 | x86-64 |
|---|---|---|
| Pieria before, default | 521 ms (1,675), 73.9 MiB | 1,866 ms (6,381), 73.6 MiB |
| Pieria after, default | 511 ms (1,659), 68.9 MiB | 1,771 ms (6,120), 73.3 MiB |
| Pieria before, 16 threads | 217 ms (1,792), 193.6 MiB | |
| Pieria after, 16 threads | 211 ms (1,722), 193.4 MiB | |
| ffmpeg, `-threads 1` | 822 ms (848), 56.5 MiB | 1,868 ms (2,120), 92.7 MiB |
| ffmpeg, default | 179 ms (952), 160.0 MiB | 777 ms (2,385), 152.1 MiB |

Wall time, processor time in brackets, peak memory. The speed rule still isn't met: 1.18 times
ffmpeg's wall time on aarch64 at 16 threads and 2.28 times on x86-64 at both programs' defaults,
and 16 threads hold more memory than ffmpeg.
