Decision: The video jobs that decode AV1 on a GPU take Pieria's own AV1 decoder on the processor
(`av1-cpu-decoder.md`) through `--api cpu` too: `pieria gpu-decode`, `trickplay`, `black-frames`
and `transcode`. It sits beside the H.264 and H.265 decoders (`gpu_decode/cpu.rs` and
`cpu/av1.rs`), behind the interface the GPU decoders share, and everything `h264-cpu-path.md`
says of H.264 holds for it but for what is below.

- **Choosing it:** where H.265 goes to the processor (`hevc-cpu-path.md`), AV1 goes, and nowhere
  else: with `--api cpu`, whatever GPUs the machine has; with `--api auto`, only where no
  `--device` is given and the machine has no GPU interface at all, where the job stopped with
  status 4 before. On a machine with a GPU nothing changes, NVDEC taking over from Vulkan Video
  (`nvdec.md`) included, but for `transcode`: there `auto` also sends it here where no Vulkan
  device decodes AV1, whatever encodes (`transcode.md`, decided 2026-12-27). VP9 is still refused by
  `--api cpu` with status 4.
- **Output** is the GPU path's: NV12 at 8 bits and P010 at 10, each frame at its own upscaled
  width and height, in output order, with the tag of the temporal unit that showed it. A hidden
  frame comes out when a later unit shows it. The first operating point is decoded, as on a GPU.
  The summary's format is that of the first frame decoded, shown or not.
- **Film grain is left out,** though the decoder can add it exactly, and `grain_left_out` counts
  the frames that asked for it: the GPU path puts frames out as decoded (`gpu-av1-decode.md`),
  and a file's previews and credits shouldn't depend on which machine made them. ffmpeg adds the
  grain, so on a file with grain a second's share of black can differ from ffmpeg's, as it can
  on a GPU.
- **What it refuses:** what `pieria-av1dec` refuses, as the first frame needing it comes, with
  status 4: the High and Professional profiles (so 4:2:2, 4:4:4 and 12 bits) and operating
  points of several spatial layers, as the GPU path does, and large scale tile decoding. A later
  sequence of another bit depth is refused too, as a GPU session refuses it: the summary and the
  layout of the frames are the first one's. A refused frame may come part way, and each job then
  ends as `h264-cpu-path.md` says.
- **Where it differs from the GPU path:**
  - Monochrome streams are decoded, with mid-grey chroma; the GPU path refuses them.
  - Frames larger than their sequence's largest, which SVT-AV1 writes with superres, are
    decoded; the GPU path drops their units.
  - A later sequence with larger frames is decoded; a GPU session opened for the first one
    refuses it.
  - A stream with a tile list OBU is refused; the GPU path passes the OBU over.
  - A reference to a slot that never held a frame predicts grey and is counted in
    `missing_references`; the GPU path stops with status 5, or predicts from another frame.
- **A unit whose sequence header changes after a frame in it is dropped** by `av1::Stream` itself
  now (`av1-stream.md`), so the processor's decoder drops it as the GPU path did already. It
  decoded that frame under the header after it.
- **Times of dropped units:** `trickplay` and `black-frames` time a frame by the units fed and not
  yet shown, and take a dropped unit's time out as it is pushed. On several threads the
  decoder's stats count that unit only once the frames before it are handed on, too late for the
  frame after it, so `Decoder::units_dropped` and `Decoder::frames_skipped` count at once.
- **Threads:** `pieria_av1dec::default_threads`, one more than the processors and at most 12, or
  `--threads` in `trickplay` and `black-frames`. `black-frames` measures on one thread then, and
  decodes every frame of its window: which AV1 frames no other needs isn't worked out.

Why: Much of what a library gains today is AV1, and a server with no GPU interface could make no
previews and find no credits in it with Pieria. Behind the one interface, each job's timing,
read-ahead, scaling and grey stay the ones checked for the GPU path. The speed rule
(`speed-and-memory.md`) isn't met: on x86-64 with four cores the decoder takes about 26 % more
time than ffmpeg's on long files, in less memory. So `auto` uses it only where the job otherwise
fails, and a host that has ffmpeg finishes sooner with it.

Checked: `gpu-decode --api cpu` wrote the bytes `pieria-av1dec` gives alone for 42 committed
streams and four WebM and MP4 files, and the frames of ffmpeg's libdav1d decoder without film
grain for the 31 of those 46 that have its checksums. Formats, counts, orders and tags equal those
of the GPU path's own reading of each stream, on 1 and 3 threads, whole, cut in two places and
with a unit broken off, but for the two monochrome streams and the one of larger frames. The
stills' and `transcode`'s pictures have ffmpeg's checksums and the files' times at 8 and 10 bits;
the preview times of a cut file and each second's share of black are ffmpeg's; refusals and
part-way refusals end with status 4. Not checked: `transcode`'s encoding after this decoder, which
needs a GPU that encodes, and what the GPU path's drivers do with the streams it refuses or drops,
which was read from its code.

Speed, provisional, as other work ran on the machine: on a 16-core aarch64 machine, a 300 s 1080p
8-bit file of ffmpeg's `testsrc2` by SVT-AV1 at 5 Mbit/s with a keyframe every 4 s, both programs
at their default threads, the median of three runs after one to warm up. Each cell is wall time,
processor time and peak memory.

| | Pieria | ffmpeg |
|---|---|---|
| `trickplay --width 320 --interval 10` | 0.16 s, 0.43 s, 93 MiB | 0.11 s, 0.63 s, 105 MiB |
| `black-frames`, 60 s from 100 s | 1.52 s, 8.65 s, 103 MiB | 2.18 s, 5.92 s, 112 MiB |
| `black-frames`, whole file | 7.42 s, 42.48 s, 125 MiB | 10.73 s, 28.49 s, 113 MiB |

All 300 seconds' shares of black were the same. These jobs were not timed on x86-64.

Date: 2026-12-24
