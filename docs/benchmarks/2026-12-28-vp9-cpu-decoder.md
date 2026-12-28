# VP9 on the processor, 2026-12-28

`pieria-vp9` decodes a 1080p-class film bit for bit as ffmpeg does, in about four times ffmpeg's
time on aarch64 and between five and six times on a small x86-64 machine, on one thread and at
the default threads alike. Its peak memory is under ffmpeg's at the default threads on both, and
on one thread on x86-64. So the speed half of the rule for taking a job over isn't met
(`docs/decisions/speed-and-memory.md`), and no command uses the decoder yet.

## Method

- **Stream.** A free film's 720 frames at 1920x818 and 8 bits, 5.1 Mbit/s, from libvpx-vp9:
  773 frames decoded, 53 of them never shown; several tile columns, frame parallel mode,
  transform sizes chosen by block.
- **Machines.** aarch64 with 16 cores, under other load (load average 5 to 16); x86-64 with 4
  cores without hardware threads, SSE4.2 at most, idle. Pieria was built for glibc in the
  `rust:1.99-slim-trixie` container for x86-64.
- ffmpeg (9.0 on aarch64, 9.1 on x86-64) ran as `ffmpeg -c:v vp9 -i IN -f null -`, which
  writes no picture, with `-threads 1` for one thread. Pieria read the same stream from an
  IVF file a chunk at a time and handed every frame on as NV12 to a sink that drops it.
- Wall time, processor time in brackets, and peak resident memory, from `time`; one run on
  aarch64, the second of two on x86-64, which differed by under 1 %.

## Result

| | Pieria, 1 thread | ffmpeg, 1 thread | Pieria, default (6) | ffmpeg, default |
|---|---|---|---|---|
| aarch64 | 10.69 s, 40 MB | 2.59 s, 32 MB | 3.20 s (10.88 s), 65 MB | 0.75 s (2.71 s), 76 MB |
| x86-64 | 35.80 s, 30 MB | 6.19 s, 74 MB | 12.50 s (37.86 s), 66 MB | 2.37 s (6.86 s), 82 MB |

The steps that led there, on aarch64 on one thread: 32.7 s as first written, with the
transforms worded as the specification's butterflies, a generic interpolation and a loop
filter a line at a time; 20.1 s with blocks predicted from the reference's samples where they
lie; 16.2 s with the loop filter over eight lines at once; 10.3 s with the transforms as
straight-line code in 32 bits.

Where the time goes on one thread on aarch64: reading symbols 1.8 s, prediction and
reconstruction 4.1 s, the loop filter 4.0 s, of which 38.5 million edges of eight lines.

Workers, on aarch64 (wall time, memory): 2 give 4.68 s, 3 give 3.50 s, 4 give 3.27 s, 6 give
3.19 s, 8 give 3.13 s and 104 MB, 12 give 2.96 s and 140 MB. A frame can't follow the frame it
is predicted from more closely than two or three rows of superblocks, and this film has 13,
so more than a few workers only hold more frames; ffmpeg's frame threads gain 3.5 times for
the same reason. The default is therefore one more worker than processors, six at most.
Reading the tile columns on a thread each takes the calling thread's reading from 1.85 s
to 1.09 s.

## What is left

ffmpeg's decoder runs hand-written vector code for prediction, the transforms and the loop
filter on both machines; Pieria's loops are plain Rust the compiler vectorizes in part. The
gap is in those three and in reading symbols, which alone takes 70 % of ffmpeg's whole time.
Vector kernels with twins (`docs/decisions/simd.md`), each kept only where it measures faster,
are the next step.
