Decision: Pieria decodes VP8 on the processor in its own crate, `pieria-vp8`, written from RFC 6386's
sections 1 to 19. The reference decoder's source files in its section 20 weren't read, nor any other
decoder's. What the text leaves out was measured from other decoders run as black boxes
(`docs/observations/vp8.md`).

- **Scope:** key and inter frames of versions 0 to 3; every intra mode; whole and split motion
  vectors with the six-tap and bilinear filters; both loop filters with their deltas; segments; golden
  and alternate frames with sign bias; one to eight token partitions; hidden frames; a new size at a
  key frame; cropping to any size from 1x1. The scaling hint in a key frame's header is
  ignored, as players do.
- **Damage:** a frame cut short is decoded as if zeros followed. A frame that can't be decoded
  is dropped and counted, as are those after it up to the next key frame, and the run goes on. Frames
  before the first key frame are passed over.
- **Output** has the shape of the other processor decoders': NV12, in the order shown, with the tag
  of the chunk that showed it.
- **Threads** (`threads.md`): `decode_threaded` decodes several frames at once, each waiting for the
  rows its vectors reach in the frames it is predicted from. Every number of threads gives the same
  frames. Planes are shared in place through `pieria-planes`. By default one more than the
  processors, at most 14 (Decided 2026-12-30; it was 8): on 16 processors 30 s of 1920x818 decode in
  0.26 s and 62 MiB, where 8 took 0.37 s and 42 MiB and ffmpeg takes 0.28 s and 119 MiB. A credits
  search takes 0.23 s, 0.32 s on 8, and ffmpeg 0.28 s. 16 gained 0.01 s more and took 65 to 71 MiB.
- **Vector kernels** (`simd.md`) for interpolation, the inverse transform and the loop filters, with safe
  twins that a test and a fuzz target compare bit for bit.

**In the commands.** `gpu-decode`, `transcode`, `trickplay` and `black-frames` always take VP8 on the
processor, under `--api auto` and `cpu`. Another `--api` refuses it with status 4, since none of
Pieria's GPU paths decodes it. It is read from WebM, Matroska, MP4 and IVF. The colour is the
container's: a key frame's one bit about colour has a single defined meaning, and encoders write it
whatever the pictures hold. The alpha layer some WebM files keep beside a frame is ignored, and the
colour decoded.

Why: older WebM files hold VP8 with Vorbis, few devices play them, and Pieria refused them. The format
is small and its specification free, and its pictures are light enough for a processor, so a GPU path
would add code for little.

Speed and memory are in `docs/benchmarks/2026-12-29-vp8-cpu-decoder.md`.

Date: 2026-12-29
