Decision: NVIDIA GPUs also encode H.264 through NVENC, NVIDIA's own interface, in the
`pieria-nvenc` crate, beside the Vulkan Video encoder, so the two can be measured on the same GPU.
Its bindings are translated by hand from one NVIDIA-authored file, `include/ffnvcodec/nvEncodeAPI.h`
of nv-codec-headers at tag n12.1.14.1 (NVENC API 12.1), MIT-licensed with NVIDIA's notice kept in
the Rust file; only what Pieria uses is translated, and the structures' sizes and field offsets are
checked at build time. Nothing else from that repository is read or used: its loader and CUDA
headers are FFmpeg contributors' code. Pieria loads `libcuda.so.1` and `libnvidia-encode.so.1`
itself at run time with `libloading` 0.9 (`ash` brings 0.8 for Vulkan), refuses drivers whose
NVENC is older than 12.1, and declares the CUDA driver calls it makes (initialise, find the first
device, create, destroy, push and pop a context, allocate, free and copy pitched memory, wait for
what was queued, and load and run a program) from NVIDIA's public CUDA Driver API reference. Every call into either library is in one module, each `unsafe`
block saying what makes it sound, and everything made through them is freed on every path. The
session's CUDA context is current only around Pieria's own calls, so other sessions and a host's
own CUDA context on the same thread are left as they were.

A session is opened for the settings asked for: H.264 High profile, NVIDIA's preset P1 to P7
with high-quality, low-latency or ultra-low-latency tuning, constant QP (one QP for I and P
pictures), CBR, or VBR peaking at twice its average, as the Vulkan encoder's does, and lookahead
and spatial adaptive quantisation only when asked for. The stream is cut into segments of a fixed
length: NVENC's GOP and IDR period are the segment, `frameIntervalP` is 1 so there are no B
pictures, and with lookahead on, its scene-cut I pictures are off so segments keep their length.
Parameter sets are left out of the pictures; Pieria asks for them once, to write before each IDR
picture itself. What the driver hands back is checked like a file: every handle for null, the
row pitch of the CUDA memory it allocates, and the parameter sets' size.

Pictures are NV12 in host memory (or planar 4:2:0 converted on the CPU), copied into the pitched
CUDA memory registered with NVENC and encoded synchronously, with up to four pictures beyond the
lookahead in flight, as the Vulkan encoder keeps. CBR and VBR use a one-second buffer at the peak
rate, starting half full, as the Vulkan encoder's does. Pieria forces an IDR picture at each
segment's start and writes the parameter sets before it, so each segment decodes alone as
Annex B. Each encoded picture is checked as the rest is: its size against the most H.264 allows
at the picture's size, and its NAL units against its place in the segment. With lookahead, a picture is
read only once the lookahead's depth of newer pictures has been submitted, or at the end of the
stream (`docs/observations/nvenc-h264-encode.md`), so a session is driven only by the encoding
loop, never through calls of its own. An encoder dropped before the end of the stream, after a
failure or a cut input, ends the stream and waits for the pictures the driver holds before
anything is freed, as NVENC's header asks.

The CUDA context is made with `CU_CTX_SCHED_BLOCKING_SYNC` (Decided 2026-12-27). By default the
driver chose to keep the encoding thread busy while it waited for a picture: 240 seconds of video to
720 lines took 5.94 s of processor time, and take 1.14 s with it, in the same time and to the same
bytes (`docs/benchmarks/2026-12-27-nvidia-start.md`).

NVENC and NVDEC share one CUDA context a device, and the last of them to go destroys it (Decided
2026-12-28), so pictures NVDEC leaves on the GPU are copied into NVENC's memory there
(`nvdec.md`, "Pictures left on the GPU").

`transcode` with `--encoder nvenc` opens the encoder while the decoder starts, for the size and depth
the options and the file say, and again if the first picture has another (Decided 2026-12-27).
Starting CUDA and opening a session takes over a tenth of a second, and waited for the first picture
before.

`pieria nvenc-encode` takes `pieria gpu-encode`'s options and prints its summary, with NVIDIA's
preset and tuning in place of a Vulkan quality level; a choice of backend on one command can
replace the two once both are in.

Why: NVENC is NVIDIA's fallback beside Vulkan Video (`gpu-per-device.md`), and measuring both on
one GPU decides which Pieria uses there. nv-codec-headers is hosted by FFmpeg, so only the files
NVIDIA wrote, under NVIDIA's MIT notice, are used, which keeps Pieria free of FFmpeg's code
(`written-from-specifications.md`). API 12.1 has every call and setting this encoder uses and
runs on older drivers than a newer header would. Loading at run time lets machines without
NVIDIA's driver run Pieria, which then says so. Linux NVENC has no asynchronous mode, as its
header says. Writing the parameter sets itself lets Pieria put them before every IDR picture, so
each segment decodes alone, and hand the same sets to an MP4 sample entry later.

Date: 2026-12-09
