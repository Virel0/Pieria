# Transcoding on NVIDIA: waiting and starting up

The same machine, files, commands and ffmpeg 6.1.1 as `2026-12-27-whole-comparison.md`: Pieria decodes
through Vulkan Video and encodes with NVENC, ffmpeg uses CUDA and NVENC. Median of three by turns,
Pieria's first.

| Job | Wall, s | Ratio | Processor, s | Processor before, s | Peak, MiB |
|---|---|---|---|---|---|
| H.264 to 720 lines | 1.055 / 0.939 | 1.12 | 0.69 / 0.69 | 1.19 | 314 / 318 |
| H.265 to 720 lines | 1.053 / 1.187 | 0.89 | 0.67 / 0.78 | 1.18 | 314 / 331 |
| H.264 at its own size | 1.292 / 1.191 | 1.08 | 0.71 / 0.71 | 1.36 | 324 / 333 |
| the last segment, after a seek | 0.560 / 0.442 | 1.27 | 0.50 / 0.36 | 0.57 | 308 / 312 |
| three at once | 2.950 / 2.605 | 1.13 | 2.73 / 2.77 | 8.18 | 919 / 981 |

- **Waiting.** The encoding thread kept a processor busy while NVENC worked. With
  `CU_CTX_SCHED_BLOCKING_SYNC` it sleeps; the bytes are the same.
- **Starting.** NVENC opened when the first picture came, 200 ms in, and took 135 ms. Opened beside the
  decoder, a late segment takes 0.55 s in place of 0.59 and a whole run 1.04 in place of 1.055 (medians
  of eight by turns), as the two drivers mostly wait for each other.
- **What is left is start and end, not speed.** 240 seconds of H.264 take 5.81 s to 720 lines (ffmpeg
  5.68) and 7.29 at their own size (ffmpeg 7.43), one run each before the encoder opened early. Vulkan takes the first 200 ms, nearly
  all in the driver, and freeing the sessions the last 190. Decoding with NVDEC into the encoder's own
  CUDA context would need no Vulkan where nothing is processed.
- **HDR10 to SDR at 720 lines** takes 1.06 s. That ffmpeg has no tone mapping with CUDA to compare with.
