Decision: Pictures decoded on the processor for the processor's H.264 encoder are scaled and
changed from 10 bits to 8 there too, by a crate of their own, `pieria-scale`, so that a server
without a GPU can convert video. Tone mapping, another matrix and burned-in subtitles stay the
picture shader's.

- **The shader's filter at the shader's places** (`pieria_gpu::picture`): Catmull-Rom's cubic or a
  triangle, stretched by the ratio where a picture shrinks, the taps' weights brought to a sum of
  one, edges repeated, and each chroma sample placed by H.273's location type. A host that has a
  GPU one day and none the next gets the same pictures but for rounding.
- **In integers.** A weight has 14 bits, a sample 14 between the two steps, and only the last step
  rounds to 8 bits. `pieria-gpu`'s tests compare its pictures with the shader's maths in 64-bit
  floats, on noise at seven pairs of sizes, both depths, ranges and filters: no sample is further
  than one from it, and 349 of 158,952 (0.2 %) are one away. Integers let the vector code be held
  to its twin byte for byte.
- **Down first, then across.** The rows around an output row are filtered into one, which is then
  filtered across, so only one row waits between the steps and no picture does. Cb and Cr are
  taken apart in between.
- **Vector code** for both steps under `simd.md`'s rules, for SSE4.1 and NEON. Across, four output
  samples whose taps lie within eight source samples of each other are read with one shuffle a
  pair of taps; that holds down to about half the size, and smaller pictures go a sample at a
  time. No AVX2: there was no such machine to time it on, and a kernel stays only with a gain
  measured. The fuzz target `scale` compares the instruction sets.
- **Limits as the shader's:** sides up to 16,384, and no more than eight times smaller. Larger
  pictures come out too, with the same code.
- **On the thread that decodes.** That thread waits for the decoder's workers most of the time, and
  scales a picture as each is handed on; a job has the encoder's threads and the decoder's already.
  Times are in `docs/benchmarks/2026-12-26-transcode-on-the-processor.md`.
- **What still takes a GPU, or is refused,** with a guess at the code each takes with its vector
  kernels, beside this crate's 1,000 lines: another matrix (300) and burned-in subtitles, whose
  bitmaps are made on the processor already (300), tone mapping (1,000, most of it kept exact
  beside the shader's), and odd sizes, which the encoder would have to crop (50). Deinterlacing is
  done nowhere yet, on a GPU or off (600). H.265 or 10-bit output would take an encoder of its own.

Why: scaling and 10 to 8 bits are what most of a host's conversions ask for. The other work of the
picture shader is more code (tone mapping needs PQ's and HLG's curves, BT.2390's and a mapping to
BT.709's colours), and each part can follow on its own.

Date: 2026-12-26
