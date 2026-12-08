# ALAC loudness on several threads, 2026-12-08

Since ALAC in MP4 and Matroska decodes on the job's threads (#191), `pieria silence` on an ALAC
file got 4 times faster, but `pieria loudness` on the same file got about 7 % slower on the
AVX-512 machine, at every thread count, and took 3 to 5 MiB more memory. This change finds why
and removes it.

## What was slow

Loudness measures on the calling thread, and that thread bounds the job: decoding keeps ahead of
it on one thread as on several. The measuring thread was timed from inside, on a build that
also ran ALAC on one decoding thread as before #191:

- The time it spent waiting for blocks was 2 to 4 ms in either case. Its time measuring the
  blocks grew instead: with one decoding thread, 9 of 16 runs measured for 314 to 319 ms and 7
  for 334 to 352 ms; with the frame-parallel decoder, 14 of 16 took 335 to 355 ms.
- It was on a processor the whole time: the kernel's count of its time waiting to run
  (`/proc/thread-self/schedstat`) was under 0.1 ms. Its processor ran at the same clock,
  about 5.5 GHz, in fast runs and slow ones, and in samples every 3 ms another thread of the
  job almost never ran on that core's second hardware thread. With the job held to one hardware thread per core (`taskset`), the
  gap stayed: 328 against 343 ms.
- What differed was interrupts. `/proc/interrupts` counted about 4,200 TLB shootdowns (requests
  to every processor running the job to flush its address translations) during one loudness
  run with the frame-parallel decoder, against 400 with one decoding thread. `strace` counted
  2,500 `munmap` calls against 490: the reading thread allocated each ALAC frame's bytes and the
  worker that decoded the frame freed them. musl's allocator, which the static build uses, then
  mapped and unmapped 12 KiB for most of the file's 3,230 frames, and each unmapping
  interrupted the measuring thread.

## The change

- The reading thread copies each frame into a run's buffer, 8 frames end to end, and frees the
  frame's own buffer itself. Workers hand the run's buffer back for reuse once its frames are
  decoded. `munmap` calls fell to 540 and shootdowns to about 500, and loudness came back to
  the speed of one decoding thread.
- `pieria-audio` no longer runs a decoding thread in front of the ALAC decoder, which reads on a
  thread of its own and decodes on workers already. That thread only copied each block again
  and held up to 3 MiB of blocks in a second queue. The stream is now chosen on the calling thread
  before any thread starts, and ALAC's blocks reach the caller straight from its decoder.

Every job printed the same loudness and silences, and wrote the same ALAC file, byte for byte,
with each build and thread count below.

## Method

The matrix's `alac.m4a` (5 minutes of 44.1 kHz 16-bit stereo, ffmpeg's `alac` encoder), timed
as `2026-12-07-matrix.md` times jobs: each command started through GNU time, the commands of a
table taking turns, the first run of each not counted; the median wall time, with the median
processor time in brackets, and the largest peak memory of the other runs. Builds are static
`x86_64-unknown-linux-musl` releases: "One decoding thread" is main at `73cb7ac` with ALAC's
frame-parallel path turned off, as before #191; "Main" is `73cb7ac`; "Buffers only" is the first
part of this change alone. The AVX-512 machine's rows ran when its 1-minute load was under 1.0
and no ffmpeg ran. Its loudness runs fall into two groups, about 320 ms and about 345 ms, with
every build, so its loudness rows take 21 runs each and its other rows 11; the low-power
machine's rows take 9.

## Results

AVX-512 x86-64, 8 cores with 2 hardware threads each. Loudness takes 4 threads by default and
silence and conversion every free core, 8 on this machine when idle:

| Job | One decoding thread | Main | Buffers only | This change |
|---|---|---|---|---|
| `loudness --threads 2` | 337 ms (635 ms), 6.4 MiB | 351 ms (670 ms), 9.6 MiB | 324 ms (650 ms), 9.4 MiB | 321 ms (630 ms), 4.9 MiB |
| `loudness --threads 4` | 322 ms (620 ms), 6.4 MiB | 349 ms (680 ms), 11.1 MiB | 321 ms (730 ms), 11.1 MiB | 326 ms (660 ms), 6.4 MiB |
| `silence --threads 4` | 303 ms (300 ms), 3.5 MiB | 78 ms (310 ms), 6.6 MiB | 78 ms (310 ms), 6.4 MiB | 78 ms (310 ms), 4.9 MiB |
| `silence --threads 8` | 303 ms (300 ms), 3.5 MiB | 46 ms (370 ms), 9.6 MiB | 46 ms (370 ms), 9.4 MiB | 46 ms (370 ms), 7.0 MiB |
| `convert --to alac --threads 4` | 319 ms (790 ms), 5.9 MiB | 174 ms (890 ms), 12.7 MiB | 160 ms (865 ms), 12.9 MiB | 160 ms (855 ms), 8.5 MiB |
| `convert --to alac --threads 8` | 325 ms (890 ms), 6.6 MiB | 149 ms (1220 ms), 16.6 MiB | 158 ms (1210 ms), 17.1 MiB | 145 ms (1210 ms), 12.5 MiB |

The "Buffers only" column, and "One decoding thread" for silence on 8 threads, come from three
earlier rounds of the same commands (11 or 12 runs each); the other columns come from the two
rounds above. TLB shootdowns in one loudness run: 395 and 444 (2 and 4 threads)
with one decoding thread, 4,174 and 5,446 on main, 492 and 697 with this change.

Low-power x86-64, 4 cores, where every job takes 4 threads by default:

| Job | One decoding thread | Main | This change |
|---|---|---|---|
| `loudness --threads 2` | 1241 ms (2250 ms), 6.7 MiB | 1210 ms (2495 ms), 11.9 MiB | 1065 ms (2300 ms), 7.2 MiB |
| `loudness --threads 4` | 1236 ms (2240 ms), 6.7 MiB | 1105 ms (2405 ms), 13.2 MiB | 1091 ms (2330 ms), 8.5 MiB |
| `silence --threads 4` | 1214 ms (1230 ms), 6.2 MiB | 332 ms (1290 ms), 10.0 MiB | 325 ms (1265 ms), 8.3 MiB |
| `convert --to alac --threads 4` | 1323 ms (3610 ms), 10.6 MiB | 1129 ms (3700 ms), 17.2 MiB | 1122 ms (3610 ms), 12.9 MiB |

Loudness on ALAC is now as fast as with one decoding thread on the AVX-512 machine (321 and
326 ms against 337 and 322 ms) and faster than either on the low-power one (1065 ms against
1241 and 1210 ms), where decoding is slow enough that the workers help the measuring thread
keep busy. Silence and conversion keep #191's gains, and every job holds 1.7 to 4.7 MiB less
than on main. Against one decoding thread, loudness holds less memory on the AVX-512 machine (4.9
against 6.4 MiB at 2 threads, the same at 4), and 0.5 to 1.8 MiB more on the low-power one,
whose 4 workers keep more frames in hand; silence and conversion hold more, as their workers
decode ahead of them.
