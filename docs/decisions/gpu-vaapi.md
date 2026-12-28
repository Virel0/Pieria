Decision: Pieria reaches AMD and Intel GPUs through VA-API with bindings of its own, in the
`pieria-vaapi` crate. They are translated by hand from libva's public headers, `va/va.h` and
`va/drm/va_drm.h`, for decoding `va/va_dec_hevc.h`, and for processing `va/va_vpp.h`, of the intel/libva repository at tag 2.24.1 (commit 710eb465c627, VA-API 1.24),
MIT-licensed with Intel's notice kept in the Rust file. Only what Pieria uses is declared, and the
structures' sizes and field offsets are checked at build time against the values the headers give
on x86-64 Linux. No bindings crate and no bindgen: Pieria loads `libva.so.2` and `libva-drm.so.2`
itself at run time with `libloading` 0.9 (`ash` brings 0.8 for Vulkan). Nothing else is
read to write this code: not the drivers' sources (Mesa, Intel's media driver) and not other
projects' VA-API code; libva's headers and documentation, the codec specifications, and drivers'
answers observed as a black box.

`pieria-vaapi` opens each DRM render node (`/dev/dri/renderD128` and up, at most 64, in the
order of their numbers), gets libva's display for it with `vaGetDisplayDRM`, turns libva's own
messages to standard error off (null error and info callbacks), starts the driver with
`vaInitialize`, and terminates the display before the node's file is closed, on every path. A list
a driver fills is sized from the driver's own `vaMaxNum*` answer, refused above 512 entries, and
the count it writes back is checked against the room given; the driver's description of itself
is read up to 256 bytes. Every call into libva is in one module, each `unsafe` block saying what
makes it sound; the report is built from the answers through a safe `Driver` trait, which tests
and a fuzz target answer with made-up values.

`pieria gpu` reports VA-API beside Vulkan, in a `vaapi` field: whether libva loaded, and for each
render node its PCI address, whether its driver started (and why not), the VA-API version, the
driver's description, and each profile it lists (at most 128) with what it does with it (at most
32 entrypoints: decode, encode, video processing) and, for decoding, the picture formats and the
largest picture it takes. The exit status is 0 when a VA-API driver started, even where Vulkan
has no device.

Decoding: `pieria gpu-decode` decodes H.264 (Constrained Baseline, Main and High, 8-bit 4:2:0,
frames and MBAFF) and H.265 (Main and Main 10, 4:2:0) through VA-API as NV12 or P010, from the
same stream front ends the Vulkan decoders use (`gpu-h264-decode.md`, `gpu-hevc-decode.md`), which
refuse the same streams (field pictures, data partitioning, slice groups, other profiles and
formats). VA-API takes each slice's header and reference lists as values, so the front ends' jobs
carry them, as the decoded picture buffer built them. The buffers of a picture (picture
parameters, scaling lists, one slice parameter buffer holding every slice's, and the slices' NAL
units in one slice data buffer) are built as plain values and checked before a driver sees them:
every slot has a surface, every slice lies inside the slice data after its start code, and every
list entry names a stored picture. A list entry naming a picture that isn't there names a stored
one instead (H.264: the first reference, or the picture itself where none is stored; H.265: the
reference nearest in output order, as the front end's current lists do), so a driver is never
handed an empty entry. Where nothing is stored to stand in, an H.264 entry names the picture
itself (its surface exists, so the driver reads only stale samples), but an H.265 entry is an
index into the stored pictures, and none would be valid, so that picture is dropped instead:
counted in `dropped_pictures` and not put out, as the front end drops a picture whose current
lists have nothing to stand in. A slice whose header leaves no slice data is left out, and a
picture left with none is dropped the same way. A picture's slice parameters and the slice
headers the front end keeps for it each stay within `Limits::max_allocation`: past it the slice
parameters are refused with a limit error, and the front end leaves out the slices past it, as it
does for a bitstream past it. A slice starting past macroblock 65,535, which VA-API's 16 bits
can't name, makes the stream one VA-API doesn't decode. H.265's `slice_data_byte_offset` counts the slice
header's bytes with its emulation prevention bytes taken out, as `va_dec_hevc.h` defines it, and
their number goes beside it. Scaling lists go
in raster order for both codecs: H.264's header says so, AMD's driver decoded H.265 only so, and Intel's
decoded it so too (`docs/observations/vaapi-decode.md`). A frame H.264 infers for a gap in `frame_num` is filled by
copying the last reference picture's surface into its own (`vaGetImage` then `vaPutImage`), as
the Vulkan decoder does. A session (config, context, one surface per slot) opens on the first
render node whose driver lists one of the stream's profiles with decoding, the picture format,
and a size it takes; a size the driver refuses when the context is made counts as not decoding
the stream (exit status 4). A node where opening the session fails for any reason is passed over
for the next; when none opens, the reason given is the first from a node whose driver started. Pictures are read out after `vaSyncSurface`, through an image derived
from the surface (`vaDeriveImage`) or, where the driver can't derive one, through an image of
Pieria's own that the driver copies into (`vaGetImage`); every plane's rows are checked to lie
inside the mapped buffer, whose size `Limits` bounds.

VC-1 is decoded through VA-API as `gpu-vc1-decode.md` says, and only when `--api vaapi` asks.

MPEG-2 (Decided 2026-12-25) is decoded through VA-API in 4:2:0, Simple and Main profile, at any size
the driver takes: progressive and interlaced frame pictures, and field pictures. The buffers are
those of `va/va.h`, filled from H.262 (02/2000).

- **One reader.** `pieria_mpeg2::jobs` reads the stream with `pieria-mpeg2`'s own decoder up to its
  slices: headers, the pairing of fields, the choice of reference frames, the pictures passed over
  and the order out are the same code. In place of decoding a picture it hands on a job: the slot to
  decode into, the slots of its references, and its slices with their headers read.
- **A driver never sees a hole.** Every picture covers each of its macroblock rows and names a
  surface that holds a frame for each reference its coding type has. A row no slice starts is
  given one that Pieria writes: it copies the frame before, or in an I-picture is grey. A second
  field that never comes is made up the same way. A slice out of order, or whose header doesn't read,
  is dropped. A P-picture with no earlier frame, which only a second field can be, names its
  own frame, and a B-picture whose earlier frame is missing names its later one.
- **What is left to the driver** is damage inside a slice's macroblocks, which only decoding them
  would find. `pieria-mpeg2` conceals the macroblocks after it from the frame before; what a driver
  shows there is its own choice, and Pieria doesn't count it. In an I-picture `pieria-mpeg2` copies
  a missing row from the frame before, where through VA-API it is grey, as a slice of an I-picture
  can't refer to another frame.
- **Field pairs** decode into one surface. The second field is another picture to the driver, but the
  surface isn't exchanged for a spare between the two.
- **Another size.** A sequence the open session can't hold opens another one, on a display of its own.
- **Who asks.** Only `pieria transcode` under `--api auto`, beside a VA-API encoder whose driver MPEG-2
  was tried on (`transcode.md`). `--api vaapi` still refuses MPEG-2 (exit status 4), in `gpu-decode` too.

Lending (Decided 2026-12-25): a decoder can hand on a picture as the surface it was decoded into
(`pieria_vaapi::Picture`) instead of reading it out, for an encoder on the same display.

- **Who owns a surface.** Whoever holds it, counted; the last to let go destroys it, so a picture
  may outlive its decoder. The decoder writes only into surfaces nobody else holds. It has spare
  ones, and a slot whose surface is still held when it is to be decoded into again takes a spare.
  A lent picture may go on being a reference, as reading it changes nothing.
- **Running dry.** A picture is lent only while the spares would still give every slot lent a
  surface to move to. Past that it is read out as before, so a slow encoder never stops the
  decoder. Where a driver refuses the spare surfaces, the session opens without them and nothing
  is lent.
- **When things are destroyed.** A driver goes on with a job after `vaEndPicture` returned, and one
  measured failed or crashed when a context went while a picture made through it was still lent
  (`docs/observations/vaapi-surfaces.md`). So a job is submitted in one place
  (`Buffers::submit`), and the surface it writes then holds everything it uses: its buffers, the
  context and config, and the surfaces it reads. They are let go of only after a wait for that
  surface said that the job is over, and the last holder destroys them. A session that ends, whether
  the size changed, something failed or its owner stopped early, first waits for all its surfaces,
  lent ones too. A job that another session submits meanwhile on a surface both hold is left to that
  session. A surface whose jobs are over isn't waited for again: the same driver crashed in
  `vaSyncSurface` on one whose context was gone. If a driver's wait fails without saying that the
  job is over, what the job uses is never destroyed. libva's header doesn't say when a buffer may
  go, so buffers are held too.
- **In which order.** `va.h` has surfaces destroyed only after every context that used them. So a
  context holds the surfaces it was made for and those its jobs wrote or read, and whoever lets go
  last, the driver's calls come in one order: buffers, context, config and surfaces, display. It
  holds at most 256, so that sessions opened over and over can't fill the GPU's memory through an
  encoder that goes on: a job with a surface past that is refused. `pieria transcode` doesn't come
  to that (it uses about 45), as it refuses a stream whose size changes.
- **Damaged pictures.** A driver says that decoding a picture failed when that picture is waited for.
  A picture made from it is reported the same way, so a scaled job fails as an unscaled one does.
- **How many spares.** As many as the pictures an encoder may hold: two waiting for it, one being
  handed over at each end, the first of the next segment and the three it keeps. Together they take
  at most four times `Limits::max_allocation`, and there are none where one surface is larger than
  that limit. With fewer, pictures are copied. Where pictures are processed, two spare ones are
  enough for the decoder: without one it waits for the job on the picture just made, on its own
  thread, and never for the encoder. An encoder slowed to 25 ms a picture got the same bytes with
  two, one and none.
- **Not lent:** pictures cropped on the left or the top, since VA-API's encoders read from the
  surface's corner, and range-mapped VC-1. These are read out.
- **Waiting.** A surface is claimed for the length of a wait, and from `vaBeginPicture` to
  `vaEndPicture`, so a wait never falls between those two on another thread. An early build in which
  it could had waits fail, and an experimental one with the claim switched off hung the GPU
  (`docs/observations/vaapi-surfaces.md`). The first also destroyed contexts too soon, and what
  caused either was not established. The claim costs a lock, and nothing runs without it.
- **One wait at a time for a context.** libva's threading guide warns of one context used from
  several threads and leaves the order to the program. The decoder and the encoder may each wait for
  a picture processed through one context, or decoded through one. On a driver measured, the second
  of two such waits was rarely told that a good picture had failed
  (`docs/observations/vaapi-surfaces.md`). So a context's jobs are waited for by one thread at a
  time, and a decoder short of surfaces waits for the pictures it processed oldest first, so the
  encoder isn't kept from one that is done. Submitting to a context while another of its
  surfaces is waited for goes on, as that was never seen to fail.

Processing (Decided 2026-12-25): a decoder can also change its pictures' size and bit depth with the
driver's video processing (`VAEntrypointVideoProc`), from surface to surface, before they are lent
or read out. The source surface is held until the picture made from it was waited for. Both sides
name the same colour standard, range and chroma siting, so colours stay as they are coded. It asks
for the driver's high-quality scaling where the size changes. Where the size isn't whole macroblocks
of 16, which an encoder reads, further jobs stretch the source's last two columns and rows over the
rest of the surface, so nobody has to pad the picture later. Each has a transparent background,
which leaves what the others wrote. They aren't put in the picture's own job, since a picture kept at its size then came
out softer, by 4 dB of luma. Where a driver refuses these jobs, the encoder pads as before.
The configuration names no format (`VAConfigAttribRTFormat`): the surfaces say it, 8 bits or 10. A
driver was seen to refuse 10 bits named there, and to write them exactly from 8 all the same
(`docs/observations/vaapi-surfaces.md`).
A driver that refuses to process at all is found out by the first picture, as an unsupported
stream (exit status 4): it is waited for at once, as a driver may take a job and fail it. Colour
siting and range go with each picture, so a stream that changes them alone keeps its surfaces. They
are those of the picture's own sequence, also for pictures put out, reordered, after the next
sequence has begun, as with the Vulkan shader (`gpu-shaders.md`). Tone mapping, subtitles and Dolby Vision aren't done here: they stay with the
Vulkan shader (`gpu-shaders.md`).
A decoder that starts over for a stream's larger pictures opens another display. Its pictures are
then processed by a session opened again there, as a driver knows only its own display's surfaces.

Pictures from host memory are processed the same way (Decided 2026-12-27), for a stream the
processor decodes and this GPU encodes (`transcode.md`): each is copied into one of three surfaces,
through an image derived from it or `vaPutImage` as an encoder's pictures are, and processed into
another. A surface is written again only once the picture made from it was waited for. Pictures of
10 bits that are to have 8 are rounded to 8 as they are copied, which is half as much to write: a
job took 5.6 s where it took 6.7 s with the driver doing it after scaling, and the SSIM of its first
300 pictures against the source was 0.99096 instead of 0.99101. On the driver measured, mapping and unmapping a
surface cost more than the copy between, so a surface in linear layout and `vaPutImage` were tried
too: the driver took the first and it was no faster, and the second was slower.

Scaling was compared with the Vulkan shader's by SSIM. As encoded, at QP 23, the two are within
0.0003 of each other at 720, 480 and 360 rows. Encoded almost without loss, the driver's is up to
0.0006 lower at 720 and 480 rows and up to 0.0018 lower at 360. At such reductions it lets fine
detail alias, and at 360 rows and one QP the encodes are 10 to 21 % larger than the shader's.
ffmpeg's `scale_vaapi` gives the same pictures. The output was the same from run to run.
Halving a picture before the last step was tried, as that takes fewer bits at the same QP. It isn't
done: at equal VMAF or SSIM against the source, over four QPs, its files were larger on both films
(`docs/observations/vaapi-surfaces.md`).
So the driver's scaling is used, and sharing surfaces with Vulkan as dma-bufs, which would keep the shader's
quality at large reductions, isn't built.

`pieria gpu-decode --api auto|vulkan|vaapi|nvdec|cpu` chooses the interface, and `--device` counts
the chosen interface's devices (render nodes for VA-API). `vulkan`, `vaapi` and `nvdec` use that
interface alone; `vaapi` refuses AV1 (exit status 4), and `cpu` decodes H.264, H.265 and AV1
on the processor (`h264-cpu-path.md`, `hevc-cpu-path.md`, `av1-cpu-path.md`).
With `auto`, the default, an H.264 or H.265
stream with no `--device` goes through VA-API where no Vulkan device offers the codec's decoding
by default and a render node's VA-API driver lists decoding for one of the codec's profiles, as
`gpu-per-device.md` says; otherwise it goes through Vulkan Video, as does any stream with
`--device`, whose numbers are Vulkan's there. VA-API is chosen before decoding starts, never as
a stand-in partway: a stream that fails through VA-API or Vulkan Video isn't decoded again
through the other. AV1 keeps the order `nvdec.md` gives (Vulkan Video, with NVDEC taking over on
NVIDIA). The choice looks at the codec only, not the profile or bit depth: a stream whose
profile the Vulkan device lacks is refused there (exit status 4) rather than sent to VA-API, and
`--api vaapi` decodes it. The summary's `api` names the interface that finished.

The ignored GPU test (`crates/pieria-vaapi/tests/gpu.rs`) compares every picture of each stream
with ffmpeg's decoder, bit for bit, except in `h264-gaps-176x144`, whose `frame_num` has a gap:
there only the four pictures before the gap must match, and the pictures after it must decode
without an error and come to as many as ffmpeg's decoder gives.

Why: `gpu-per-device.md` makes VA-API the path on GPUs whose drivers don't offer Vulkan Video by
default, such as Intel's Gen11 graphics and AMD's integrated Raphael graphics, where it decodes
more codecs than Vulkan would even behind Mesa's debug switches. libva's headers are MIT and
small enough to translate the part Pieria uses, as the NVENC bindings are (`nvenc.md`), which
keeps the code Pieria's own and adds no dependency. Loading at run time lets machines without
libva run Pieria and say so. A host picks a node from the report, so it lists each one with its
driver's answers rather than one verdict. Building the buffers as values from the front ends Vulkan
already uses keeps one reading of each stream for both interfaces, and lets tests and fuzzing
check what reaches a driver without a GPU. The pictures after a gap in `frame_num` predict from
frames the stream doesn't hold, so H.264 leaves what they decode to undefined, and Intel's and
AMD's drivers differ there (`docs/observations/vaapi-decode.md`): comparing them would test the
driver, not Pieria, while the pictures before the gap, the picture count and the absence of
errors still check that the gap is handled.

Date: 2026-12-10
