Decision: The video jobs that decode H.264 on a GPU take Pieria's own H.264 decoder on the
processor (`h264-cpu-decoder.md`) as one more interface, `cpu`, beside `vulkan`, `vaapi` and
`nvdec`: `pieria gpu-decode`, `trickplay`, `black-frames` and `transcode`. It sits behind the
interface the GPU decoders share (`gpu_decode/cpu.rs`), so each job feeds it, times its pictures
and handles them as it does a GPU's.

- **Choosing it:** `--api cpu` decodes H.264 on the processor whatever GPUs the machine has, and
  H.265 and AV1 as `hevc-cpu-path.md` and `av1-cpu-path.md` say;
  any other codec is refused with status 4 (MPEG-2, which
  `trickplay`, `black-frames` and `transcode` always decode on the processor, is unchanged). With
  `--api auto`, the default, an H.264 stream with no `--device` goes to the processor only where the machine has
  no GPU interface at all: no render node in the system's device files, no NVIDIA library for
  NVDEC (`libcuda.so.1` and `libnvcuvid.so.1` don't load), and no Vulkan device listing a video
  decoding operation. They are asked in that order, the cheapest first, and only until one is
  found, so on a Linux machine with a GPU the answer is a directory listing and `auto` chooses as
  before. The choice is made before decoding starts: a GPU that fails part way never hands a
  stream to the processor, as VA-API never takes over from Vulkan Video (`gpu-vaapi.md`).
- **9 and 10 bits, and the profiles above High:** with `auto` and no `--device`, `gpu-decode`,
  `trickplay` and `black-frames` send H.264 of 9 or 10 bits at 4:2:0 to the processor on every
  machine, as MPEG-2 always goes there: no GPU interface here decodes it, so with a GPU the job
  would only end with status 4. A stream of 8 bits at 4:2:0 that says High 10 or High 4:2:2 goes
  there too, for the same reason: the GPU path takes only Baseline, Main and High (decided
  2026-12-25). Every other 8-bit stream keeps the choice above. Where a file was probed
  (`trickplay`, `black-frames`), the probe says it; `gpu-decode` reads the stream's units ahead to
  its first sequence parameter set, at most 16 MiB of them, and then decodes those first. Only an
  H.264 stream under `auto` is read ahead. A named GPU interface or `--device` still ends with
  status 4, and so does a stream that begins at 8 bits and turns to 10 part way, on a GPU or not.
  `transcode` sends them to the processor too, by the probe, and as with MPEG-2 (`transcode.md`)
  whatever `--device` says, which then numbers the encoder's GPU (decided 2026-12-25). Other H.264
  it sends there with no `--device` where no GPU decodes H.264 (`transcode.md`, decided 2026-12-27).
- **What it refuses:** what `pieria-h264` refuses, as the first picture needing it begins:
  profiles other than Baseline, Main, High, High 10 and High 4:2:2 at 4:2:0, formats other than
  4:2:0 at 8, 9 or 10 bits, slice groups, data partitioning, SP and SI slices. A later sequence
  of another bit depth than the first picture's is refused too, as `av1-cpu-path.md` refuses
  AV1's: the summary and the layout of the frames are the first one's. The status is 4, as the
  GPU path gives for what it doesn't decode. Field pictures (PAFF) and MBAFF frames are decoded,
  as `pieria-h264` decodes them (decided 2026-12-14). A sequence parameter set can change at any IDR picture,
  so a refused picture can come part way, after pictures were handed on:
  - `gpu-decode` then removes OUT (a regular file; a device or pipe is left), so no frames of a
    stream it refused are left behind;
  - `trickplay` leaves the sheets already full, as it does when a GPU stops part way, with the
    status saying the previews aren't whole;
  - `transcode` leaves the segments already whole and listed and the list not ended, as it does
    when a GPU stops part way; the segment the picture fell in is neither written nor listed.
  `black-frames` prints nothing then, as on a GPU.
- **Output:** the GPU path's. Each frame is NV12, or P010 at 9 and 10 bits, cropped, in output
  order, with the tag of the unit its first slice came in, so `gpu-decode` writes the same bytes
  (raw or YUV4MPEG2), and `trickplay`, `black-frames` and `transcode` time and use pictures as they
  use a GPU's. The summary's `api` and the jobs' `decoder` say `cpu`; `gpu-decode`'s `device` says
  `processor`, its setup time is 0, and its format (profile, level, sizes, `interlaced`) is the
  first picture's sequence's, worked out as the GPU path works it out, with the depth the sequence
  says (9 for 9 bits, written in P010's top bits, and as 10-bit samples in YUV4MPEG2). Its stats
  are the GPU path's counters; the decoder's own damaged slices and concealed macroblocks aren't in
  the summary.
- **Threads:** pictures decode on one thread more than the processors offered, at most 16, as
  ffmpeg's decoder takes (`threads.md`), or on `--threads` in `trickplay` and `black-frames`; `black-frames` then measures on one thread, as
  for MPEG-2, whose decoding threads already keep the processors busy.
- **Processing** (`--scale`, `--depth`, `--matrix`, `--tonemap`, subtitles; `transcode`'s
  `--height` and a depth change) happens only in Vulkan Video's decoders, so `--api cpu` with it
  is refused with status 2, as `--api vaapi` is, and `auto` with it chooses Vulkan Video as
  before, but in `transcode` for the streams only the processor decodes: their pictures are
  processed on the encoder's GPU's Vulkan device, as MPEG-2's are (`transcode.md`).
- **Encoding after it** (`transcode --encoder auto`): no GPU decoded the stream, so the encoder
  is settled before decoding starts. With `--device`, it numbers the GPU as it does after a
  GPU's decoding: Vulkan Video on that Vulkan device, then VA-API on the render node of the same
  GPU; without Vulkan devices, VA-API on that render node. Without it, the GPUs that list
  encoding of the codec at the depth asked for are tried in order, every Vulkan device that
  isn't of type `cpu` (lavapipe's, say) before any render node, as `auto` tries Vulkan Video
  before VA-API, and the first whose encoder opens for the settings and the source's size is
  taken. None is status 4, saying no GPU encoder was found, before anything is decoded or
  written. A named encoder (`--encoder vulkan`, `vaapi` or `nvenc`) is used as named.

Why: Melete runs on servers with no GPU that decodes H.264, or none at all, and the processor's
decoder decodes every stream at hand bit for bit as ffmpeg's decoder does (decided 2026-12-12).
Behind the same interface, each job's timing, read-ahead, scaling, grey and JPEG code stay the
ones checked against ffmpeg for the GPU path. A machine with a GPU keeps the GPU path: its
choices and the owner's routing rules (`gpu-per-device.md`, `nvdec.md`) don't change, and a GPU
that fails is reported rather than covered by a slower path. Refusing what the decoder doesn't do
yet is better than wrong pictures: Melete falls back to ffmpeg for those files, as it does today
where no GPU decodes them. For 10 bits there is no GPU path to keep, so nothing is lost by the
processor taking it everywhere (decided 2026-12-24).

Checked: a stream whose third IDR picture begins a High 4:4:4 sequence, after 12 frames (a field
picture until fields were decoded): `gpu-decode` leaves no OUT, raw or YUV4MPEG2; `trickplay`
leaves its first sheet; `transcode`'s decoding hands on the pictures before it and stops with
status 4. The encoder choice after the processor is
tested with the GPUs' lists injected, and the whole `transcode --api cpu` run on a machine with
no GPU stops with the no-encoder status and message and nothing written. `gpu-decode --api cpu`
writes every frame of the 19 streams of `pieria-h264` (three of field pictures, three with
MBAFF frames), the GPU decoders' two H.264 streams and `pieria-cli`'s H.264 stream as an
elementary stream, in Matroska and in MP4 (24 inputs), byte for byte as `pieria-h264` decodes the stream alone and, by CRC-32, as
ffmpeg's decoder does (the files the GPU path's tests check against); YUV4MPEG2 output is the
GPU path's writer's, byte for byte. Three more MBAFF streams, refused until MBAFF was decoded,
are written as `pieria-h264` decodes them, the GPU decoders' one also as ffmpeg's decoder does. `trickplay
--api cpu` takes the keyframes ffmpeg takes from the cut MP4 file (its recorded times), and its
sheets from the Matroska and MP4 files are byte for byte those made from `pieria-h264`'s own
pictures; `black-frames --api cpu` gives every second of four windows of an H.264 file what
ffmpeg's `blackframe` gave, on one thread and on three; `transcode`'s decoding hands on every
picture as ffmpeg's decoder does, at its file's time. On a machine with no GPU interface, `auto`
chose the processor and the existing tests that accept either a GPU's result or status 4 now
check the processor's result.

At 9 and 10 bits (2026-12-24): `gpu-decode` with no `--api` writes the frames of four 10-bit
streams (CAVLC, CABAC, MBAFF, field pictures), three of them from Matroska too, and of a 9-bit one
as YUV4MPEG2, as ffmpeg's decoder does by CRC-32; `trickplay` takes the keyframes ffmpeg takes from
a High 10 file, and `black-frames` gives every second of its four windows what ffmpeg's
`blackframe` gave, with the default threads, one and three. The choice is tested for every
interface, codec and device, and the reading ahead for a stream cut before its first sequence
parameter set, one with none, and one that turns to 10 bits after beginning at 8. An 8-bit High
stream relabelled High 10 and High 4:2:2 is refused by the reader the GPU interfaces share, and
written by `gpu-decode` with no `--api` as ffmpeg's decoder decodes the original (2026-12-25). On
an x86-64 machine whose GPU decodes H.264 through VA-API, six 8-bit streams went to `vaapi` or were
refused as before, and relabelled, all twelve went to `cpu` and gave the originals' bytes;
`transcode` of 9- and 10-bit streams to H.264 and H.265, and of a relabelled one to H.264, gave
every picture in order at the file's times, scaled or not (2026-12-25).

Speed, on a 300-second 1080p High H.264 file made from `testsrc2` (B-frames, a keyframe every 4
s), on a 16-core aarch64 machine against ffmpeg 9.0 with its default threads, median of three runs
after one: `trickplay --width 320 --interval 10` took 0.27 s to ffmpeg's 0.44 s (0.87 s of CPU
to 0.55 s, peak 75 MiB to 77 MiB); `black-frames` over a 60-second window took 1.96 s to 0.56 s
(8.1 s of CPU to 4.9 s, peak 75 MiB to 148 MiB), and over the whole file 9.9 s to 2.4 s. Black
frames on the processor are slower than ffmpeg's: the speed rule (`speed-and-memory.md`) isn't
met there yet, and `auto` uses it only where the job otherwise fails with status 4.

Date: 2026-12-25
