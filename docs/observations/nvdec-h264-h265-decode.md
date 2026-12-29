# Decoding H.264 and H.265 through NVDEC, as observed

Run on 2026-12-28 on the NVIDIA GPU of `nvdec-av1-decode.md`, driver 580.196.07, the binary built for
x86-64 against glibc. Every picture was compared with what ffmpeg's software decoder puts out, used as a
black box.

| Streams | Pictures | Exact |
|---|---|---|
| The 15 small streams of `crates/pieria-nvenc/tests/units.rs` (`STREAMS`) | all | all |
| 30 s of 1920x818 as H.264, as H.265, and as 10-bit H.265 (`pieria gpu-decode`) | 720 each | all |

The small streams cover B pictures as references, macroblock pairs of fields, CAVLC, scaling lists,
weights, several slices, open groups of pictures, windows (one that starts inside the picture) and 10
bits. Kept on the GPU, their pictures equal those read out.

- **H.265 below 144 lines is refused** before anything reaches the driver, by the smallest size
  `cuvidGetDecoderCaps` gives.
- **Previews are the same.** `pieria trickplay` gives byte for byte the same files through NVDEC and
  through Vulkan Video for the three long clips.
- **NVDEC reads the slice headers itself**, so Pieria gives it no reference lists or weights for H.264.
- **One surface can't stand for several stored frames.** On 2026-12-29 two H.264 streams with pictures
  lost ran on the GPU, each frame inferred for the gap named with the surface of the picture before it.
  With one reference frame all 11 pictures were exact. With five, where a picture's stored frames named
  one surface up to five times, NVDEC gave status 9 (an error it concealed). So each inferred frame now
  has a surface of its own, into which NVDEC decodes a P picture whose macroblocks are all skipped: the
  picture before it, sample for sample. Pieria's own H.264 decoder and ffmpeg's both decode that picture
  so; it has yet to run on the GPU.

The health check before and after each batch found nothing.
