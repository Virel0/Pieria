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
  With one reference frame all 11 pictures were ffmpeg's. With five, where a picture's stored frames named
  one surface up to five times, NVDEC gave status 9 (an error it concealed). So each inferred frame now
  has a surface of its own, into which NVDEC decodes a P picture whose macroblocks are all skipped: the
  picture before it, sample for sample.
- **Decoded so, both streams come out exact.** The second's pictures after the gap are ffmpeg's of the same
  stream with the three missing pictures written out (`tests/files/fill-gap.py`). ffmpeg's of the stream
  as it is differ from them in 48 to 102 of 38,016 samples, by 8 at most: H.264 leaves those pictures
  undefined, and the other GPU routes differ from ffmpeg there too (`vaapi-decode.md`).
- **An H.265 list may name one picture twice.** Where a picture is missing the front end names the nearest
  one decoded instead (`gpu-hevc-decode.md`), at times twice in a list. A stream of 23 pictures, its second
  dropped, decoded without an error. Six pictures after the loss differed from those of the processor's
  decoder as it was then, with mid-grey for the lost one; the GPU's were the nearer to the whole
  stream's, by 2 to 10 dB. The rest were the same.

The health check before and after each batch found nothing.
