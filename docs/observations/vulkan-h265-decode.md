# Decoding H.265 through Vulkan Video, as observed

`pieria gpu-decode` was run on 2026-12-09 on the AVX-512 x86-64 machine of
`vulkan-video-capabilities.md`: its NVIDIA discrete GPU (driver 580.196.07) and its AMD
integrated GPU (Mesa 25.2.8 RADV, with `RADV_PERFTEST=video_decode`, which is for development
only, as `gpu-per-device.md` says). The binary was built for x86-64 against glibc (it needs
symbol versions up to GLIBC_2.35).

Every picture was compared with ffmpeg 7.0.2's software decoder, used as a black box: ffmpeg
decoded each stream to raw NV12 or P010 (`-fps_mode passthrough -f rawvideo -pix_fmt nv12` or
`p010le`), Pieria did the same, and the two were compared picture by picture by MD5, in output
order.

## Bit-exactness

The ten streams of `crates/pieria-headers/tests/files/hevc` (libx265, 64x64, a few pictures
each), on AMD; NVIDIA's driver decodes H.265 from 144x144, so it refused them all, saying so:

| Stream | What it has | AMD |
|---|---|---|
| open-gop | B-pyramid, CRA pictures with RASL pictures, explicit weights | 20 of 20 |
| slices | three slices a picture with wavefront entry points, 16x16 coding tree blocks | 6 of 6 |
| main10 | Main 10, default scaling lists, lossless coding units, IDR with RADL pictures | 10 of 10 |
| sublayers | three temporal sub-layers | 12 of 12 |
| sps-sets | short-term sets in the sequence parameter set | 24 of 24 |
| scaling | scaling lists of its own, predicted from each other | 2 of 2 |
| pyramid | B-pyramid of seven, four references, an IDR picture halfway | 24 of 24 |
| cut | open-gop from its first CRA picture: its RASL pictures left out | 12 of 12 |
| eos | open-gop, an end of sequence, then cut | 30 of 30 |
| mid | cut a few pictures before the CRA picture | 12 of 12 |

`mid` starts with three pictures before its first IRAP picture. H.265 starts decoding at an
IRAP picture (clause 8.1.3), so Pieria leaves them out with the CRA picture's three RASL
pictures; ffmpeg decodes those three anyway, against references that aren't there, and puts
out 15 pictures. Pieria's 12 are ffmpeg's last 12.

The same kinds of stream made at 176x144 for the GPU test (`crates/pieria-gpu/tests/files`),
the scaling lists counting up in raster order so a list given in the wrong order shows: 76 of
76 pictures on each GPU.

Nine 1080p streams, 240 pictures each at 30 per second, made by libx265 (preset fast) from
ffmpeg's `testsrc2` and `mandelbrot`: open GOPs with a CRA picture every 48 and RASL pictures;
a B-pyramid of seven B-frames with five references; Main 10 with open GOPs; Main 10 with fades,
explicit weights in P and B slices and the default scaling lists; four slices a picture with
wavefronts; wavefronts on 32x32 coding tree blocks; fades with explicit weights; three temporal
sub-layers; and the first stream cut at its second CRA picture (192 pictures put out). All
2,112 pictures matched on each GPU. x265 has no option for tiles or dependent slice segments,
and no other H.265 encoder was at hand, so neither was checked on a real stream.

A 4:2:2 10-bit stream and a 4:4:4 one (libx265's range extension profile) were refused on both
GPUs with exit status 4, naming the profile. The H.264 streams of `vulkan-h264-decode.md`'s
kinds (a B-pyramid, weights, MBAFF, 120 pictures each at 1080p) still matched on both GPUs.

## Damaged streams

The 1080p open-GOP stream with its second picture removed decoded on both GPUs: 239 pictures,
10 slices counted as missing references, the pictures that referred to the lost one decoded
from the picture nearest them instead. Five copies with 40 bits of slice data flipped each (the
headers left whole) decoded to 240 pictures on both GPUs without an error.

## How the drivers behaved

- **Sizes:** NVIDIA's driver decodes H.265 from 144x144 to 8192x8192; AMD's took the 64x64
  streams.
- **Decoded pictures and DPB pictures:** as for H.264, NVIDIA offers only
  `DPB_AND_OUTPUT_COINCIDE` and AMD only `DPB_AND_OUTPUT_DISTINCT`; both were used. Both offered
  P010 (`G10X6_B10X6R10X6_2PLANE_420_UNORM_3PACK16`) for 10-bit pictures and references, and let
  them be copied out.
- Nothing H.265 needed went beyond what H.264 decoding already does for the drivers: the
  structures a decode names kept until its command buffer is done, sessions at least 256x256.

## Speed

The 1080p streams, decoded to `/dev/null`; each pictures-per-second figure is the middle of
three runs, measured as in `vulkan-h264-decode.md` (the time in the decoder less reading,
writing and setup, copying every picture back to the host included). ffmpeg decoded on the CPU
with its default threads (16), to `-f null`.

| Stream | NVIDIA pictures per second | AMD pictures per second | NVIDIA whole run (s) | ffmpeg whole run (s) | NVIDIA CPU (s) | ffmpeg CPU (s) |
|---|---|---|---|---|---|---|
| open GOPs, 8-bit | 1,507 | 309 | 0.31 | 0.20 | 0.15 | 0.95 |
| five references, 8-bit | 1,542 | 312 | 0.30 | 0.17 | 0.16 | 1.20 |
| four slices, 8-bit | 1,488 | 302 | 0.31 | 0.29 | 0.15 | 1.00 |
| weighted, 8-bit | 1,520 | 311 | 0.31 | 0.23 | 0.16 | 0.88 |
| Main 10 | 1,181 | 304 | 0.35 | 0.29 | 0.16 | 1.23 |
| Main 10, weighted | 1,206 | 279 | 0.34 | 0.24 | 0.14 | 1.44 |

Setup took 45 to 54 ms on NVIDIA and 1 to 3 ms on AMD; AMD's whole runs took 0.84 to 0.96 s.
Peak memory was 192 to 193 MB on NVIDIA at 8 bits and 210 to 211 MB at 10, 132 to 133 MB on
AMD, against ffmpeg's 156 to 167 MB at 8 bits and 223 to 235 MB at 10. In the comparison runs,
where each decode came straight after ffmpeg's decode of the same stream, AMD measured 506 to
951 pictures per second on the same streams; the table's runs followed one another.
