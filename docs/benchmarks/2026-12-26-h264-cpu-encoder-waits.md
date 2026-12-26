# How the H.264 encoder's rows wait, 2026-12-26

A macroblock row of `pieria-h264enc` can't pass the row above. Where it came up with it, its thread
gave its processor away up to 800 times and then slept 50 microseconds at a time. In a film's minute
of `pieria transcode` it did so 10.7 million times. Now the row is left and its thread takes other
work ([h264-cpu-encoder.md](../decisions/h264-cpu-encoder.md)). The bytes are the same.

## Method

- **One binary, four ways to wait.** A build with a switch, which isn't in the tree, so that where
  the compiler puts the code is the same for all. That alone moves the encoder by up to 7 %: the
  same source took 14.7 or 15.8 s on one thread.
  - *Yields*: as before.
  - *Left*: as now, after 50 looks at the row above.
  - *Blocks*: 50 looks, then the thread is parked until the row above is eight macroblocks past
    what is needed.
  - *Sleeps*: 50 looks, then 50 microseconds at a time.
- **x86-64**: 4 cores without hardware threads, reserved while a job ran, glibc build.
  **aarch64**: 16 cores, 12 of them fast, shared with other work, so its times are less certain.
- **The encoder alone** codes a public film from raw files: 480 pictures of 1280x720 at
  3 Mbit/s and 360 of 1920x1080 at 6. **The jobs** take a minute of it, H.264 at 1920x1080, in ten
  parts of six seconds, decoding included.
- Every run of a size on a machine wrote the same bytes, whatever the threads and the way to wait.

## The encoder alone

Wall and processor time in seconds, means of two rounds on x86-64 and of three to six on aarch64:

| Machine | Rows | Threads | Yields | Left | Blocks |
|---|---:|---:|---:|---:|---:|
| x86-64 | 720 | 1 | 14.69, 14.62 | 14.69, 14.62 | 14.67, 14.61 |
| x86-64 | 720 | 2 | 7.57, 15.05 | 7.56, 15.05 | 7.57, 15.05 |
| x86-64 | 720 | 4 | 4.07, 16.09 | 4.06, 16.04 | 4.08, 16.06 |
| x86-64 | 720 | 8 | 4.66, 18.41 | 4.24, 16.72 | 4.34, 16.56 |
| x86-64 | 1080 | 2 | 11.54, 22.95 | 11.54, 22.96 | 11.55, 22.96 |
| x86-64 | 1080 | 4 | 6.21, 24.54 | 6.22, 24.55 | 6.23, 24.55 |
| aarch64 | 1080 | 2 | 3.46, 6.90 | 3.46, 6.90 | |
| aarch64 | 1080 | 4 | 1.80, 7.15 | 1.80, 7.17 | |
| aarch64 | 720 | 12 | 0.48, 5.39 | 0.45, 5.09 | 0.48, 5.06 |
| aarch64 | 1080 | 12 | 0.82, 8.98 | 0.77, 8.63 | 0.84, 8.50 |

- **Up to a thread a core nothing changes**: rows seldom come up with each other then.
- **With more threads than cores**, as beside a decoder, leaving rows takes 9 % off.
- **On twelve threads** it takes 6 % off, and more the busier the machine: 40 % at 1080 rows in an
  earlier round, with a load of about 14. Sleeping took 0.52 and 0.88 s there, longer than
  the yields.
- **Peak memory** on twelve threads at 1080 rows went from 134 to 145 MiB, and is within 1 MiB on
  x86-64 up to four threads: rows left keep what they have.

## Whole jobs

On x86-64, four threads for the encoder and the decoder's own, wall and processor time in seconds,
the means of three rounds at 720 rows, but one run of sleeps after 200 looks, and one run
each at 1080:

| Rows | Yields | Left | Blocks | Sleeps |
|---:|---:|---:|---:|---:|
| 720 | 22.99, 90.3 | 22.05, 86.5 | 22.03, 85.6 | 21.98, 86.1 |
| 1080 | 33.70, 133.3 | 33.03, 131.0 | 32.95, 129.5 | |

- **Leaving rows takes 4 % off** the wall and processor time at 720 rows and 2 % at 1080. The system
  takes processors away 45,000 times in a job where it took 790,000.
- **Blocking would take 1 % less processor time** for the same wall time on four cores: with rows
  left more of them are in work, and 7 % more reads miss the last cache. On twelve threads it took 7
  to 9 % more wall time than leaving them. Leaving also has no thread wait inside a row, so there is
  one wait for a failed job to end and not two.

## The builds before and after

Two builds of each, with the compiler's default layout and with functions aligned to 64 bytes, two
runs of each, on x86-64:

| Rows | Layout | Before | After |
|---:|---|---:|---:|
| 720 | default | 22.70, 89.50 | 22.06, 86.72 |
| 720 | functions at 64 | 22.77, 89.57 | 22.32, 87.71 |
| 1080 | default | 33.32, 131.59 | 33.02, 130.72 |
| 1080 | functions at 64 | 33.19, 131.48 | 33.50, 132.79 |

The time the system takes falls from 3.5 to 0.5 s at 720 rows and from 2.5 to 0.6 at 1080 in both.
The last row is slower all the same, by 1 %. The processor's counters say that build runs as many
instructions and misses the cache as often as the other build after the change, in 2 % more cycles,
so that is where its code lies and not how it waits. Both builds before the change were alike.

## What was tried and left

- **Looks before a row is left:** 10, 50 and 200 are alike alone; in a job 200 took 0.4 s more
  processor time than 50, and 1,000 took 2.8 s more.
- **How far the row above must be before a row goes on:** 2, 8, 16 and 40 macroblocks past what its
  next one needs are alike.
