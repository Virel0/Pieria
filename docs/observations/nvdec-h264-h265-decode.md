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
- **Streams with lost pictures weren't run on the GPU.** `STREAMS` leaves them out; a test of their own
  has them (`stands_in_for_lost_pictures_as_ffmpeg_does`). Which surfaces NVDEC would be given for them
  is checked without a GPU.

The health check before and after each batch found nothing.
