Decision: The video jobs that decode VP9 on a GPU take Pieria's own VP9 decoder on the processor
(`vp9-cpu-decoder.md`) where no GPU of the machine decodes it: `pieria gpu-decode`, `trickplay`,
`black-frames` and `transcode`, under `--api auto` with no `--device`. It sits beside the H.264,
H.265 and AV1 decoders (`gpu_decode/cpu.rs` and `cpu/vp9.rs`), behind the interface the GPU
decoders share, and everything `av1-cpu-path.md` says of AV1's frames, threads and refusals holds
for it but for what is below.

- **Choosing it:** the other codecs go to the processor where the machine has no GPU interface at
  all. VP9 goes there where it has none VP9 was seen to decode exactly through
  (`gpu-vp9-decode.md`): NVIDIA's Vulkan Video driver first, then Intel's VA-API driver, and else
  the processor. So a GPU that encodes and doesn't decode VP9, and one whose driver wasn't
  checked, leave it to the processor too; each such job stopped with status 4 before. The drivers
  are asked once a run (`vp9_choice::here`), and before decoding starts: a GPU that fails part way
  never hands the stream over. With `--device`, which numbers Vulkan's devices, a device that
  isn't one of those is refused as before.
- **`--api cpu` takes VP9** in all four commands (Decided 2026-12-28), whatever GPUs the machine
  has, as it takes the other three codecs. It ended with status 4 at first.
- **Output** is the GPU path's: NV12 at 8 bits and P010 at 10, each frame at its own size, in the
  order shown, with the tag of the chunk that showed it. Hidden frames in superframes, frames
  shown again, segments and frames of another size part way come out as the decoder's own tests
  have them.
- **What it refuses,** with status 4, as the first frame needing it comes: profiles 1 and 3, whose
  chroma isn't 4:2:0; 12 bits, which `pieria-vp9` decodes but P010 and the encoders don't hold, as
  the GPU path refuses them; and a later key frame of another bit depth, as a GPU session refuses
  it.
- **Where it differs from the GPU path:** decoding also starts at an intra-only frame, which the
  GPU path passes over up to the next key frame.
- **`trickplay`** decodes only the key frames it shows, each alone, filtered as they are for
  every other job. **`black-frames`** leaves out the frames between the last one
  it measures and the next key frame (decided 2026-12-28, `black-frames.md`), and decodes every
  other: a VP9 frame leaves probabilities, motion vectors and a segmentation map to the next one
  even where no later picture is predicted from it. The one picture a second it measures is the
  only one read out (`Decoder::set_wanted`, as VA-API's decoders have it), and where its grey is
  the luma alone, which is where the file's own colour description names no matrix or full range
  (`black-frames.md`), the decoder leaves the chroma out (`Decoder::set_luma_only`): no luma
  sample of VP9 depends on a chroma one, so the shares are the same.
- **`transcode`** settles the encoder before decoding starts, as after the other decoders on the
  processor, and processes the pictures where `transcode.md` says for what no GPU decodes: by the
  VA-API driver that encodes them where it does all that's asked for, and else on the processor
  or the encoder's Vulkan device. A stream Intel's VA-API driver decodes is resized and brought to
  another bit depth there for a VA-API encoder; one that asks for more (tone mapping, burned-in
  subtitles), or for another encoder, goes to the processor, as VA-API's decoders do no more.
- **Threads:** `pieria_vp9::default_threads`, one more than the processors and at most 12 (decided
  2026-12-29; 8 before). `trickplay` and `black-frames` take at most 8, or `--threads`: past 8 the
  search holds more memory than ffmpeg's (`docs/benchmarks/2026-12-29-vp9-cpu-threads.md`).

Why: VP9 was the one codec of a library's files that a server without the right GPU could make no
previews of, find no credits in and not transcode with Pieria. Behind the one interface each job's
timing, read-ahead, scaling and grey stay the ones checked for the other decoders. VP9's rule asks
for a driver seen to decode it exactly, not for any GPU, because `auto` already refused every
other driver, and a refusal is all the processor's decoder replaces.

Against ffmpeg (`docs/benchmarks/2026-12-28-vp9-cpu-ten-bits.md`), the credits search takes 0.76
times its wall time on a low-power x86-64 machine, at 8 and at 10 bits, but 1.03 for a file that
names a colour matrix, and a transcode to 720 lines of H.264 0.95 times. Previews take a sixteenth of
its time or less there and on an aarch64 machine (`2026-12-28-vp9-cpu-faster.md`). A plain decode
still takes 1.03 times ffmpeg's at 8 bits and 1.11 at 10 there. A host that must not lose time can
leave a search of files that name a matrix to ffmpeg where no GPU decodes VP9.

Checked: every frame of 36 committed streams at 8 and 10 bits through the shared interface has
libvpx's checksum, on 1 and 3 threads. Formats, counts, orders and tags equal those of the GPU
path's own reading of each stream, whole, cut in two places and with a chunk broken off, but
where a cut stream starts at an intra-only frame. `gpu-decode` wrote those frames from IVF, WebM
and MP4; the preview times and each second's share of black of a WebM file are ffmpeg's; and
`transcode` encoded every picture once at its file's time, as it is, scaled, from 10 bits and from
PQ to SDR, and from a later segment on.

Date: 2026-12-28
