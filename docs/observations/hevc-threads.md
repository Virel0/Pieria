# How many threads ffmpeg's HEVC decoder takes, as observed

`pieria_hevc::default_threads` gives the count of worker threads ffmpeg's HEVC decoder takes
when it is given none (`docs/decisions/threads.md`). That count was found from outside, by
counting the threads of a running ffmpeg, as `h264-threads.md` did for H.264; its source was
not read.

## Method

ffmpeg decoded an HEVC stream and threw the frames away (`ffmpeg -i IN -f null -`), with no
`-threads` and with several counts before `-i`. A script read the process's thread count every
50 ms while it ran (`/proc/PID/task` on one machine, `ps -M` on the other) and kept the most.

- **x86-64, 4 cores without hardware threads, ffmpeg 9.1,** with the processors it may run on
  limited by `taskset -c` to 1, 2, 3 and 4, on a 1080p Main stream. The threads' names
  (`/proc/PID/task/*/comm`) show the decoder's workers as `av:hevc:df0`, `av:hevc:df1` and so on.
- **aarch64, 16 cores, ffmpeg 9.0.2,** all 16 offered, on 1080p streams: Main, Main of intra
  pictures only, and Main 10.

## Threads counted

| processors offered | `-threads 1` | `-threads 3` | no `-threads` | `-threads 0` | workers by default |
|---|---|---|---|---|---|
| 1 | 6 | 9 | 6 | 6 | none (1 decoding thread) |
| 2 | 8 | 11 | 11 | 11 | 3 |
| 3 | 9 | 12 | 13 | 13 | 4 |
| 4 | 10 | 13 | 15 | 15 | 5 |
| 16 | 21 | | 37 | 37 | 16 |

On x86-64 the workers are counted by name; the rest are ffmpeg's other threads. On 16
processors `-threads 2` gave 23, `-threads 8` 29, `-threads 15` 36, `-threads 16` 37,
`-threads 17` 38 and `-threads 20` 41: N workers more than `-threads 1` has, so the default is
16 workers, and a count asked for isn't capped there. The three streams gave the same counts.

## What follows

ffmpeg's HEVC decoder, given no count, takes what its H.264 decoder takes: no worker on 1
processor, one more than the processors from 2 up, and at most 16. Not observed: counts between
5 and 15 processors, and machines with hardware threads.

Date: 2026-12-23
