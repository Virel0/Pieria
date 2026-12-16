# How many threads ffmpeg's H.264 decoder takes, as observed

`pieria_h264::default_threads` gives the count of worker threads ffmpeg's H.264 decoder takes
when it is given none (`docs/decisions/threads.md`). That count was found from outside, by
counting the threads of a running ffmpeg; its source was not read.

## Method

ffmpeg decoded an H.264 stream to raw frames (`ffmpeg -i IN -f rawvideo -pix_fmt yuv420p -y
/dev/null`), once with no `-threads`, once with `-threads 0` and once with each of `-threads 1`
to `-threads 6` before `-i`. A script read the process's thread count every 50 ms while it ran
(`ps -M` on one machine, `/proc/PID/task` on the other) and kept the most.

- **x86-64, 4 cores without hardware threads, ffmpeg 9.1,** with the processors it may run on
  limited by `taskset -c` to 1, 2, 3 and 4. There the threads' names (`/proc/PID/task/*/comm`)
  show the decoder's workers as `av:h264:df0`, `av:h264:df1` and so on.
- **aarch64, 16 cores, ffmpeg 9.0.2,** all 16 offered (the system there gives no way to limit
  them without administrator rights), on four streams: 1080p High, 1080i MBAFF, 720p Main and 176x144.

## Threads counted

| processors offered | `-threads 1` | `-threads 2` | `-threads 3` | `-threads 4` | no `-threads` | workers by default |
|---|---|---|---|---|---|---|
| 1 | 6 | 8 | 9 | 10 | 6 | none (1 decoding thread) |
| 2 | 10 | 12 | 13 | 14 | 13 | 3 |
| 3 | 12 | 14 | 15 | 16 | 16 | 4 |
| 4 | 14 | 16 | 17 | 18 | 19 | 5 |
| 16 | 37 | 39 | | 41 | 53 | 16 |

`-threads N` from 2 up adds N threads to what `-threads 1` has: N workers, and the decoding
thread then hands pictures to them. `-threads 0` gave what no `-threads` gives on both machines
(53 threads on 16 processors; 6, 13, 16 and 19 on 1 to 4). On 16 processors `-threads 8` gave 45, `-threads 15` 52,
`-threads 16` 53, `-threads 17` 54 and `-threads 20` 57, so a count asked for isn't capped at 16;
only the default is. The threads' names agree: with all 4 processors, `df0` to `df4`, five
workers; with 2, `df0` to `df2`; with 1, none. The other threads (reading, filtering, writing)
grow with the processors too, but aren't the decoder's.

## What follows

ffmpeg's H.264 decoder, given no count, takes:

- 1 thread, and no worker, where the process may run on 1 processor;
- one worker more than the processors it may run on from 2 up (3 for 2, 4 for 3, 5 for 4);
- at most 16 (16 for 16 processors, not 17).

It follows the processors the process may run on (`taskset` changed the count) and the load
doesn't change it (the aarch64 machine was under other load, load average 13 to 22, and gave
16). The count was the same for every stream, whatever its size or coding. Not observed: counts
between 5 and 15 processors, and machines with hardware threads, where the count may follow the
cores or the threads; Pieria takes the processors `std::thread::available_parallelism` offers,
which counts hardware threads.

Date: 2026-12-16
