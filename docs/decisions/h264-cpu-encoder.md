Decision: Pieria encodes H.264 on the processor with an encoder of its own, the crate
`pieria-h264enc`, written from ITU-T H.264's free 2024 edition and published papers, so that a
server with no usable GPU can convert video without ffmpeg. This first part is a correct encoder
at a constant quantiser with its threading model in place; rate control and the work on quality
and speed follow, and the host apps keep ffmpeg until it passes the speed rule.

- **The job to match** is ffmpeg's libx264 at `-preset veryfast` with a target bit rate, a cap
  and a buffer, key pictures forced at given segment starts, 8-bit 4:2:0 output, often scaled to
  1080p or 720p, at default threads. The goal is no more wall time and no more memory than that at
  the same quality and bit rate (`speed-and-memory.md`), on x86-64 with glibc and on aarch64.
- **Sources:** the specification, through the tables and clause references `pieria-h264` and
  `pieria-gpu` already hold from it (the specification's own text was not opened again for this
  part), and papers that describe methods rather than a code base, each named where
  it is used: Sullivan and Wiegand 1998 and Wiegand et al. 2003 (choosing modes by distortion
  plus λ times bits), Sullivan and Sun 2005 (dead-zone rounding), Zhu, Lin and Chau 2002 (hexagon
  search), and Meenderinck et al. 2009 (the wave of rows). No source of x264, OpenH264, the JM
  reference software, FFmpeg or any other encoder or decoder is read, nor descriptions of their
  code. ffmpeg and libx264 are run as black boxes, to check streams and to compare with.
- **Tools used:** High profile; I and P pictures, each predicted from the one before; all of
  Intra 4x4, 8x8, 16x16 and chroma prediction; inter partitions down to 8x8 with vectors at
  quarter samples; the 4x4 and 8x8 transforms chosen by macroblock; P_Skip; CABAC with
  `cabac_init_idc` 0; the deblocking filter at its default strength; I_PCM where a macroblock's
  levels would take more than the 3,200 bits it may (A.3.1), which is told from an estimate.
- **Tools left out:** B pictures, scene cuts, a changing quantiser and rate control, which come
  next. CAVLC, as every device the apps serve decodes CABAC in High profile. Interlaced coding,
  weighted prediction, several references, partitions under 8x8, scaling matrices and other
  formats than 8-bit 4:2:0: each costs time at this speed, or no job asks for it. Odd sizes are
  refused, as 4:2:0 cropping goes by two samples.
- **Threads: a wave of macroblock rows down each picture and across pictures,** with one slice a
  picture. A row is coded once the row above is ahead of it and the reference picture's rows its
  vectors can reach are deblocked: vectors reach at most 40 samples down, so a row waits for
  three rows more of the reference than its own. That bound is the format's, not the thread
  count's. A picture's deblocking and its entropy coding each go strictly down its rows, done by
  whichever thread brings the row they wait for, while others code rows of this picture and the
  next. The other models weighed:
  - *Several slices a picture* were measured with libx264 (`-qp 28`, 1080p): four cost up to 6 %
    more bits on a low-rate clip, eight up to 10 % and sixteen up to 15 %, at a slightly lower
    SSIM, and on 16 cores sixteen slices were slower than libx264's own frame threads on all three
    clips (0.24 to 0.30 s against 0.18 to 0.21 s).
  - *Independent segments* need a segment's pictures in memory for each thread, some 540 MB each
    at 1080p for six seconds, and a live job waits for them.
  - *One thread a picture* is what libx264 does: fast, but its peak was 510 to 560 MB at 1080p on
    16 cores and about 330 MB on 4.
  The wave costs no bits, and one more thread costs a row's working memory; a picture more is kept
  in work for every three threads.
- **The same bytes** come out for the same input and settings at any thread count, and on every
  architecture: nothing a row reads depends on when it is coded, and no choice uses floating
  point. Rate control has to keep this: it may read only the sizes of pictures a fixed distance
  back in coding order, not those that happen to be done.
- **No `unsafe`:** a reconstructed picture is kept as one strip for each macroblock row, one
  thread's alone while it is made and never changed once others may read it. A row copies the
  lines its vectors can reach out of the reference's strips into a window of its own, with the
  picture's edges repeated. That is some 22 MB of copying for a 1080p picture. Vector code, when
  it comes, is the one place `unsafe` is allowed (`simd.md`).
- **Rate control, as planned:** a target, a cap and a buffer, held to the hypothetical reference
  decoder's rules (annex C) by a check of its own in the tests. Until then the level written
  counts only the picture's size and rate, not its bits, and the least compression ratio of
  A.3.1 isn't enforced.
- **Exactness is checked** by reconstructing every picture in the encoder and comparing it, byte
  for byte, with what `pieria-h264` and ffmpeg decode: the tests hold fifteen synthetic streams
  with ffmpeg's checksums, the fuzz target `h264_encode` decodes whatever it encodes and codes it
  again on more threads, and `bench/h264_speed.py` compares every stream it times.
- **Quality and speed are measured** by `bench/h264_speed.py` on synthetic 1080p clips at four
  quantisers against libx264's veryfast preset at constant quantisers, with SSIM and, where
  ffmpeg has it, VMAF, as BD-rate (`bench/bd_rate.py`), with wall time, processor time and peak
  memory. Constant quantisers leave out libx264's adaptive quantisation and rate control, so the
  comparison that decides, at the job's own command, waits for Pieria's rate control.
  The first numbers are in `docs/benchmarks/2026-12-25-h264-cpu-encoder.md`.

Why: every H.264 encoder Pieria has is a GPU's, so a server without one keeps ffmpeg for its most
common job. The threading model comes first because it decides what may depend on what: slices
would have to be paid for in bits for good, and whole pictures in memory. Starting from an
encoder whose every picture is known to be what decoders make lets the later work on speed be
checked against unchanged bytes.

Date: 2026-12-25
