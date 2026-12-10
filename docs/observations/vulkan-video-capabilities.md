# What three test machines' Vulkan drivers offer for video, as observed

`pieria gpu` was run on 2026-12-08 on three machines: once plainly, and on the two Linux
machines again with Mesa's development switches that reveal Vulkan Video on chips where Mesa
hides it (`RADV_PERFTEST=video_decode,video_encode` for AMD, `ANV_DEBUG=video-decode,video-encode`
for Intel). The Linux binary was built for x86-64 against glibc (it needs symbol versions up to
GLIBC_2.35). Device names, serial numbers, UUIDs and PCI bus addresses are left out here.

| Machine | Loader | Devices | Exit status |
|---|---|---|---|
| AVX-512 x86-64 | 1.3.275 | NVIDIA discrete GPU (driver 580.196.07, Vulkan 1.4.312); AMD integrated GPU (Mesa 25.2.8 RADV, Raphael, Vulkan 1.4.318); Mesa's llvmpipe CPU device | 0 |
| low-power x86-64 | 1.4.363 | Intel Gen11 integrated GPU (Mesa 26.3.1 ANV, Vulkan 1.4.363) | 0 |
| arm64 desktop | none | none: `"vulkan":"no-library"` | 4 |

ash 0.38 looks only for `libvulkan.so.1` on Linux and for the unversioned `libvulkan.dylib` on
Apple systems, so on the arm64 desktop a loader installed only as `libvulkan.1.dylib` would also
read as no library; it had neither.

## What each driver offered

Run plainly, only the NVIDIA driver offered any video codec operation; the AMD and Intel
devices listed none, and llvmpipe none either way. With the switches:

| Driver | Decode | Encode |
|---|---|---|
| NVIDIA | H.264 8-bit 4:2:0; H.265 8, 10 and 12-bit, 4:2:0 and 4:4:4; AV1 8 and 10-bit 4:2:0; VP9 8, 10 and 12-bit 4:2:0 | H.264 8-bit, 4:2:0 and 4:4:4; H.265 8 and 10-bit, 4:2:0 and 4:4:4; AV1 8 and 10-bit 4:2:0 |
| AMD, with `RADV_PERFTEST` | H.264 8-bit; H.265 8 and 10-bit; AV1 8 and 10-bit; VP9's operation bit without its extension | H.264 8-bit; H.265 8 and 10-bit |
| Intel, with `ANV_DEBUG` | H.264 8-bit 4:2:0; VP9 profile 0 (8-bit) and profile 2 (10-bit); H.265's operation bit without its extension | H.264 8-bit 4:2:0; H.265's operation bit without its extension |

The limits each answered with, for 4:2:0 8-bit in the most common profile:

| Driver and operation | Largest picture | DPB slots, active references | Rate control | Quality levels | Highest bitrate |
|---|---|---|---|---|---|
| NVIDIA H.264 decode | 4096 x 4096 | 17, 16 | | | |
| NVIDIA H.265, AV1, VP9 decode | 8192 x 8192 | 16, 16 | | | |
| NVIDIA H.264 encode | 4096 x 4096 | 17, 16 | constant QP, CBR, VBR | 5 | 120 Mbit/s |
| NVIDIA H.265 encode | 8192 x 8192 | 16, 15 | constant QP, CBR, VBR | 5 | 120 Mbit/s |
| NVIDIA AV1 encode | 8192 x 8192 | 17, 7 | constant QP, CBR, VBR | 7 | 120 Mbit/s |
| AMD H.264 decode | 4096 x 4096 | 17, 16 | | | |
| AMD H.265 decode | 8192 x 4352 | 17, 16 | | | |
| AMD AV1 decode | 8192 x 4352 | 9, 7 | | | |
| AMD H.264 encode | 4096 x 4096 | 17, 2 | constant QP, CBR, VBR | 2 | 1,000 Mbit/s |
| AMD H.265 encode | 8192 x 4352 | 17, 1 | constant QP, CBR, VBR | 2 | 1,000 Mbit/s |
| Intel H.264 decode | 4096 x 4096 | 17, 16 | | | |
| Intel VP9 decode | 4096 x 4096 | 12, 3 | | | |
| Intel H.264 encode | 4096 x 4096 | 16, 16 | constant QP only | 1 | 0 (none given) |

NVIDIA and Intel decode into the reference picture itself (`coincide`); AMD needs separate
output and reference pictures (`distinct`). Each driver offered NV12-like two-plane formats:
`G8_B8R8_2PLANE_420_UNORM` for 8-bit, `G10X6_B10X6R10X6_2PLANE_420_UNORM_3PACK16` for 10-bit,
and on NVIDIA the 12-bit, 16-bit and 4:4:4 equivalents. AMD also offered the 8-bit format for
10-bit H.265 and AV1 output (but not as a reference picture), as a way to decode 10-bit video
straight to 8-bit.

## Compared with the plan

The engine plan expected, from the drivers' published support and an earlier look with other
tools on the same machines:

- **NVIDIA, on by default: decode H.264, H.265, AV1, VP9; encode H.264, H.265, AV1.** As
  observed. AV1 encoding and VP9 decoding are queried through structures Pieria declares itself
  (ash's headers predate them); NVIDIA's driver answered both and Intel's answered VP9, which
  checks those declarations against two independent drivers.
- **AMD's integrated GPU hidden by default; with the switch, decode H.264, H.265 and AV1,
  encode H.264 and H.265, no AV1 encode, no VP9.** As observed. The driver sets VP9's decode
  bit on its video queue without listing `VK_KHR_video_decode_vp9`, so Pieria reports the
  operation with `"extension": false` and asks nothing more about it.
- **Intel Gen11 hidden by default; with the switch, decode H.264 and VP9, encode H.264, no
  H.265.** As observed, with one addition: the queue sets H.265's decode and encode bits, but
  the extensions aren't listed, so H.265 isn't usable there. H.264 encoding offers constant QP
  only, one quality level and no maximum bitrate, which rules out bitrate-targeted encoding
  through Vulkan on this chip; VA-API, the plan's path for it, does more.

## What the answers can't be trusted for

Each driver accepted profiles a codec doesn't define for the chroma format or bit depth asked:
every H.264 profile at 4:4:4 on NVIDIA's encoder (Baseline and Main allow only 4:2:0), H.265's
Main profile at 12-bit 4:4:4 on NVIDIA's decoder, and every chroma format, monochrome included,
for every codec on AMD's, while offering only 4:2:0 picture formats for them. So the query
answers whether the hardware handles a chroma format and bit depth, not whether the profile
allows it: Pieria has to check a stream's profile against its chroma format and bit depth
itself, and treat a profile as usable only when a picture format for its chroma format is also
offered.

## Instances per process, and tests in parallel

Run on the NVIDIA GPU (driver 580.196.07) beside the AMD integrated GPU and llvmpipe:

- **The 19th instance has no NVIDIA GPU.** A process that creates and destroys Vulkan instances
  one after another sees the NVIDIA GPU in the first 18 (`vkEnumeratePhysicalDevices` lists it
  with its 253 extensions) and not from the 19th on, which list only the AMD GPU and llvmpipe;
  the process's open files stay at the same count (32 while NVIDIA is listed), so nothing
  Pieria holds is left open. Whether a device was created in an instance makes no difference.
  One command opens one instance, so this matters only to a process that opens many: the GPU
  tests open one or more each, and run in another order than their names' (in parallel, or
  shuffled), the tests after the 18th instance fail with "the device doesn't offer" the codec.
  In name order the tests past it are the two that don't need the NVIDIA GPU.
- **Tests in parallel could deadlock** when a device was destroyed on one thread while another
  thread that had used Vulkan exited, which each test's own thread does when tests run in
  parallel. Every Vulkan test now runs its body on one thread that lives as long as the test
  process (`on_gpu_thread`): 40 rounds of the 9 GPU tests with 8 test threads finished without
  a hang. Holding a lock wouldn't have been enough, since a test's thread exits after the test
  has let it go. Run them with `--test-threads=1` still, to keep the name order above.
