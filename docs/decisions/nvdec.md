Decision: NVIDIA GPUs also decode AV1 through NVDEC, NVIDIA's own decoding interface, in the
`pieria-nvenc` crate beside NVENC. Its bindings are translated by hand from one NVIDIA-authored
file, `include/ffnvcodec/dynlink_cuviddec.h` of nv-codec-headers at tag n12.1.14.1 (NVDEC API
12.1, the release the NVENC bindings name), MIT-licensed with NVIDIA's notice kept in the Rust
file; only the decoder's calls and structures Pieria uses are translated, their sizes, field
offsets and bit fields checked against the header as a C compiler lays it out. NVIDIA's own
parser (`cuvidCreateVideoParser`, in `dynlink_nvcuvid.h`) isn't used: Pieria's AV1 front end
(`pieria_gpu::decode::av1::Stream`, gpu-av1-decode.md) reads the stream and fills NVDEC's
picture parameters, as it fills Vulkan's. `libnvcuvid.so.1` is loaded at run time with
`libloading`, beside `libcuda.so.1`, whose calls are those NVENC declares plus
`cuDeviceGetName`, from NVIDIA's public CUDA Driver API reference.

- **What is decoded:** what the Vulkan path decodes (the Main profile, 4:2:0, 8 bits as NV12 and
  10 bits as P010, odd sizes with their chroma rounded up), where `cuvidGetDecoderCaps` says the
  GPU decodes it and puts it out as NV12 or P016. Film grain is never added and is counted in
  `grain_left_out`, as on the Vulkan path, so the two put out the same frames.
- **Sizes:** the decoder is created for the first frame's size (rounded up to even), and a frame
  of another size is refused with the reason (exit status 4 from the command line): NVDEC puts
  out a frame smaller than its surfaces scaled up to them, and `cuvidReconfigureDecoder` between
  frames didn't change that. Superres frames keep their upscaled size, so they decode. A frame
  of another profile or bit depth than the first is refused too, and a first frame outside the
  device's smallest and largest sizes before any decoder is made, and a frame of an odd width or
  height: NVIDIA's driver decoded those otherwise than libdav1d, given the odd size or the even
  one; Vulkan Video decodes them, so with the default routing they never reach NVDEC.
- **What a decode is given:** the frame's OBUs from its frame header to its last tile, with each
  tile's first byte and the byte after its last; the picture buffer slot as the surface; the
  surface of every one of AV1's eight reference slots in `ref_frame_map`; each reference's
  surface, `FrameWidth` and `FrameHeight`; the primary reference frame's surface, or 0xFF for
  none; `FrameRestorationType` for each plane; and CDEF secondary strengths as coded. Each is
  how NVIDIA's driver decoded frames as libdav1d did, and the header's comments allow other
  readings (docs/observations/nvdec-av1-decode.md).
- **Decode status:** the status of each decode is read with `cuvidGetDecodeStatus` once a later
  frame has been copied out, and before a surface is decoded into again; one that isn't success
  stops the decoder with an error (exit status 5), as the Vulkan path stops at a failed result
  status query.
- **Untrusted input:** before a frame reaches the driver, its slot, references and reference
  slots are checked against the decoder's nine surfaces, its size against the decoder's and
  the device's smallest, and its tiles against AV1's 64 columns and rows, the frame's layout and
  its bitstream. What the driver hands back is checked: the decoder handle, each mapped
  surface's address and row pitch, and every status. The checks are fuzzed (`nvdec_av1`).
- **Routing (owner, 2026-12-10): Vulkan Video first, NVDEC as the fallback.** `pieria
  gpu-decode --api auto` (the default) decodes through Vulkan Video. Where Vulkan Video stops
  partway on AV1 because the driver failed a frame (a failed result status query, a failed
  Vulkan call or a timeout, exit status 5), the stream is decoded again from its start through
  NVDEC on the first CUDA device, and the frames already written are passed over, so the output
  goes on where it stopped: both paths put out every frame as libdav1d does. NVDEC also takes an
  AV1 stream over where Vulkan Video can't decode it at all (no Vulkan, or the stream refused)
  before any frame is written. The summary counts the frames decoded again
  (`redecoded_frames`). `--api vulkan`, `--api vaapi`, `--api nvdec` and `--api cpu`
  (`h264-cpu-path.md`, `hevc-cpu-path.md`, `av1-cpu-path.md`) use one interface only.
  H.264 and H.265 go through
  Vulkan Video, or through VA-API where `auto` chooses it before decoding starts (gpu-vaapi.md);
  NVDEC never takes them over there.

VC-1 is decoded through NVDEC too, when `--api nvdec` asks, and in `pieria transcode` under
`auto` for its Advanced profile (`gpu-vc1-decode.md`, `transcode.md`). AV1 frames carry the tag
of the temporal unit that shows them, as VC-1's and VP9's pictures carry theirs, which
`pieria transcode` times them by.

**H.264 and H.265** (Decided 2026-12-28). NVDEC decodes them too, where `--api nvdec` asks and in
`pieria transcode` beside NVENC (`transcode.md`); for `gpu-decode` the routing above stands. Their
pictures can then stay on the GPU for NVENC, which Vulkan Video's can't without memory shared between
the two.

- **What is decoded:** what the Vulkan path's front ends take, 4:2:0 at 8 bits, and H.265 at 10 bits.
  The front ends are the same (`pieria_gpu::decode`); NVDEC reads the slice headers itself.
- **One format a decoder.** A later sequence of another size, window or bit depth, or that holds more
  pictures, is refused with status 4, as Vulkan Video's and VA-API's decoders refuse it.
- **A window that starts inside the picture** is copied from where it starts.
- **Frames missing from an H.264 stream** (a gap in `frame_num`) get a copy of the picture before them,
  as in Vulkan Video's decoder. NVDEC has no call that copies a surface, and fails a picture whose
  stored frames share one (`docs/observations/nvdec-h264-h265-decode.md`), so it decodes a P picture
  with every macroblock skipped into the missing frame's surface. Pieria writes that picture, a few
  bytes, and it reaches the driver only after a gap. Every slot's picture is on the surface of its own
  number.
- **Structures** `CUVIDH264PICPARAMS`, `CUVIDH264DPBENTRY` and `CUVIDHEVCPICPARAMS` come from the same
  header, checked the same way. Laying them out is part of the `h264_decode` and `hevc_decode` fuzz
  targets, for every picture the front ends give.

**MPEG-2** (Decided 2026-12-30). `pieria transcode` has NVDEC decode MPEG-2 beside NVENC, or where
`--api nvdec` asks (`transcode.md`); no other command does.

- **What is decoded:** the Main and Simple profiles in 4:2:0: frame and field pictures, interlaced
  frames, the stream's own matrices, open groups of pictures. MPEG-1 has a codec number of its own in
  NVDEC and stays on the processor: it's rare, and would need trying apart.
- **The front end** is `pieria-mpeg2`'s, which VA-API's decoder uses too (`pieria_mpeg2::jobs`). A frame's
  two field pictures are decoded into one surface, and its status is read once, after the second. A
  second field that is a P-picture may refer to the first, so it may name the surface it's decoded into.
- **Damage is mended before the driver sees it.** NVDEC reads the slices itself, and what a driver does
  with a damaged one isn't known. So every slice is read through first, each code of each macroblock,
  without decoding it (`jobs::Stream::checked`). A slice is kept up to its last macroblock that follows
  H.262. What no slice then covers is made up: a copy of the earlier frame, or grey in an I-picture. A
  vector that points outside its reference picture, which H.262 doesn't allow (7.6.3.8), counts as damage, and
  a matrix's weight of 0, which it doesn't allow either, becomes 1. So the driver gets whole pictures
  only, a damaged stream finishes, and the decoder never changes part way.
- **What that costs:** the processor still reads every coefficient's code, though it reconstructs
  nothing. VA-API's decoder is given slices as they are, as before.
- **Where the frames differ from the processor's:** H.262 leaves the inverse DCT's rounding to the
  decoder (Annex A), so samples may differ slightly. In a damaged stream, an I-picture's lost macroblocks
  are grey where the processor shows the frame before, and a slice whose vectors leave the picture is
  made up from there on where the processor repeats the picture's edge.
- **One format a decoder**, as for H.264 and H.265. A sequence that turns from progressive to interlaced
  or back may change its coded height by a row of macroblocks (720 lines, say), and is then refused with
  status 4 though the size shown stays the same.
- **The structure** `CUVIDMPEG2PICPARAMS` comes from the same header, checked the same way. The
  `mpeg2_decode` fuzz target reads any bytes as a stream and checks that each picture the driver would be
  given is whole and names only surfaces that hold a frame.

**Pictures left on the GPU** (Decided 2026-12-28). A decoder can hand its pictures on as
`GpuPicture`s in CUDA memory instead of copying each to host memory (`set_lending`), and NVENC takes
them by a copy on the GPU (`Encoder::push_decoded`). `transcode.md` says when it's used.

- **One context.** Both use one CUDA context a device, shared, since memory belongs to a context. It
  is destroyed, and NVIDIA's libraries closed, when the last encoder, decoder or picture goes.
- **A copy, not NVDEC's surface.** Each picture is copied from the mapped surface to memory of its
  own, and the copy waited for before the surface is given back: a surface mapped longer would
  hold up decoding, and NVDEC allows few at once. The memory is used again once its picture is
  dropped, so a run takes as many as are in use together: `transcode` decodes two ahead of the
  encoder. One picture's size is checked against the limits; how many are held is up to the host.
- **Smaller sizes are NVDEC's to make.** Its scaler puts surfaces out at the size asked for at no
  measured cost. It is nearer the source than ffmpeg's `scale_cuda` at every size to 1/2.25, as near
  as Pieria's shader to about half the size, and worse than it past that, so 1/2.25 (1080 rows
  to 480) is the limit.
- **10 bits to 8 are a program's.** NVDEC was seen not to put 10-bit AV1 out as NV12
  (`docs/observations/nvdec-kept-pictures.md`). The program is short PTX, NVIDIA's documented
  assembly language, written for Pieria and translated by the driver; it needs no NVIDIA compiler
  to build, and rounds each sample as the shader does. Full-range video, and video whose range
  isn't known, aren't given to it, as in the full range 1023 of 10 bits is 255 of 8, which a shift doesn't give.
- **Sizes a container gets wrong.** What is done on the GPU is chosen by the size the file gives. The
  decoder checks its first frame against that, and `transcode` starts again through host memory
  where they differ, before anything is written.
- **What is checked:** a picture's size and depth against the encoder's, its context against the
  encoder's, every address and row pitch CUDA gives, and every status. The program writes only
  inside the size it is told, which is the size the memory was allocated for.

Why: NVIDIA's Vulkan driver (580) fails inter frames of AV1 streams of eight tiles or more that
don't use `use_ref_frame_mvs`, and Pieria's Vulkan decoder stops there (gpu-av1-decode.md);
NVDEC decodes those streams on the same GPU, every frame as libdav1d does. Vulkan Video stays
first, with NVDEC as NVIDIA's fallback, as gpu-per-device.md decides; decoding again from the
start costs the frames before the failure once more, and keeps the output whole without a seam.
Using Pieria's own front end keeps one reading
of the stream on every path, already fuzzed, and keeps NVIDIA's parser, which reads untrusted
input in the driver's process, out of it. The header files used are NVIDIA's alone; the
repository's loader and CUDA headers are FFmpeg contributors' code and are neither read nor
used (written-from-specifications.md, nvenc.md).

Date: 2026-12-10
