Decision: The video jobs that decode H.265 on a GPU take Pieria's own HEVC decoder on the
processor (`hevc-cpu-decoder.md`) through `--api cpu` too: `pieria gpu-decode`, `trickplay`,
`black-frames` and `transcode`. It sits beside the H.264 decoder in `gpu_decode/cpu.rs`, behind
the interface the GPU decoders share, and everything `h264-cpu-path.md` says of H.264 holds for
it but for what is below.

- **Choosing it:** where H.264 goes to the processor, H.265 goes, and nowhere else: with
  `--api cpu`, whatever GPUs the machine has; with `--api auto`, only where no `--device` is
  given and the machine has no GPU interface at all, where the job stopped with status 4 before.
  On a machine with a GPU nothing changes, but for `transcode`, whose `auto` also sends it here
  where none decodes H.265 (`transcode.md`, decided 2026-12-27). AV1 goes the same way (`av1-cpu-path.md`), and VP9 is
  refused by `--api cpu` with status 4.
- **What it refuses:** what `pieria-hevc` refuses, as the first picture needing it begins, with
  status 4: chroma formats other than 4:2:0, bit depths other than 8 and 10, the range
  extensions' tools, tiles together with wavefronts, and profiles past the range extensions'. A
  refused picture may come part way, and each job then ends as `h264-cpu-path.md` says. One kind
  of stream is taken that the GPU path refuses: 4:2:0 at 8 or 10 bits marked with a range
  extensions profile whose tools it doesn't use, as x265 marks intra-only streams.
- **Output** is the GPU path's: NV12 at 8 bits and P010 at 10, cropped, in output order, each
  frame with the tag of the unit its first slice segment came in. The pictures H.265 leaves out
  where decoding starts (an open GOP's RASL pictures, and any before the first IRAP picture) are
  counted as `skipped_pictures` and take their times with them. The summary's format is that of
  the first picture decoded, not of one left out, so a stream with none to decode is status 5.
  HDR and Dolby Vision change nothing here: the base layer is decoded, and what a job says or
  does of them comes from the file or from Vulkan Video's processing, as before.
- **Threads:** `pieria_hevc::default_threads`, the count ffmpeg's HEVC decoder takes, or
  `--threads` in `trickplay` and `black-frames`. `black-frames` measures on one thread then.
- **Groups of pictures aren't cut short:** `black-frames` leaves out the pictures of the highest
  sub-layer that no other is decoded from, as on a GPU, but not the end of each group of
  pictures, as it does for H.264 (`black-frames.md`).

Why: A library holds many HEVC files, and a server with no GPU interface could make no previews
and find no credits in them with Pieria. Behind the one interface, each job's timing, read-ahead,
scaling and grey stay the ones checked for the GPU path. The decoder takes up to 2 % more time
than ffmpeg's on two of four streams on x86-64
(`docs/benchmarks/2026-12-23-hevc-cpu-x86-64.md`), so the speed rule (`speed-and-memory.md`)
isn't met everywhere, and `auto` uses it only where the job otherwise fails.

Checked: `gpu-decode --api cpu` wrote the bytes `pieria-hevc` gives alone for 32 committed streams
and four Matroska and MP4 files, on 1 and 3 threads, and the frames of ffmpeg's decoder for the 25
of those 36 that have its checksums. Counts, orders, tags and format equal those of the GPU path's
own reading of each stream, whole and cut. The stills' and `transcode`'s pictures have ffmpeg's
checksums and the files' times at 8 and 10 bits; the preview times of a file cut inside an open
GOP and each second's share of black are ffmpeg's; refusals and part-way refusals end with
status 4. Not checked: `transcode`'s encoding after this decoder, which needs a GPU that encodes.

Speed, provisional, as other work ran on the machine: on a 16-core aarch64 machine, a 300 s 1080p Main file of
ffmpeg's `testsrc2` with a keyframe every 4 s, both programs at their default threads, the median
of three runs after one to warm up. Each cell is wall time, processor time and peak memory.

| | Pieria | ffmpeg |
|---|---|---|
| `trickplay --width 320 --interval 10` | 0.18 s, 0.89 s, 103 MiB | 0.56 s, 0.66 s, 103 MiB |
| `black-frames`, 60 s from 100 s | 0.67 s, 3.61 s, 106 MiB | 1.39 s, 6.00 s, 174 MiB |
| `black-frames`, whole file | 3.27 s, 17.89 s, 105 MiB | 6.27 s, 27.64 s, 169 MiB |

All 300 seconds' shares of black were the same. Nothing was measured on x86-64.

Date: 2026-12-24
