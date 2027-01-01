Decision: `pieria transcode FILE DIR` is Melete's HLS transcode job as one command: the video of a
Matroska or MP4 file, a transport or program stream, or an AVI or ASF file decoded on the GPU (or, as below, on the
processor), its pictures processed there (scaling, tone mapping, burned-in subtitles) and encoded on the GPU again, an audio stream converted to AAC LC, FLAC or ALAC, or
copied, written as HLS segments that start where the host's `--starts` say. It joins pieces
Pieria already has, with no codec of its own:

- **Decoding** as `pieria gpu-decode` chooses: through Vulkan Video wherever it decodes the
  codec and pictures are processed; otherwise through VA-API where no Vulkan device
  decodes an H.264 or H.265 stream and a VA-API driver does, which then also scales and changes the
  bit depth (below); H.264, H.265 and AV1 on the processor
  with `--api cpu` or where the machine has no GPU interface at all (`h264-cpu-path.md`,
  `hevc-cpu-path.md`, `av1-cpu-path.md`), VP9 there where no GPU decodes it (`vp9-cpu-path.md`), MPEG-2 there unless
  VA-API encodes and decodes it, MPEG-4 Part 2 and VP8 always there (`mpeg4-part2-decoder.md`, `vp8-decoder.md`), and
  H.264 of the kinds no GPU takes (9 and 10 bits, and the profiles above High: `h264-cpu-path.md`)
  always there, and under `auto` what this machine's GPUs don't decode (below). Decided
  2026-12-18: NVDEC is used too. `--api nvdec` decodes every codec Pieria's NVDEC decodes
  (AV1, VC-1 and VP9, since 2026-12-28 H.264 and H.265, and since 2026-12-30 MPEG-2), and `auto` takes VC-1's Advanced
  profile through NVDEC, on CUDA's first device, where NVIDIA's libraries load and no
  `--device` is given (under `auto` it numbers Vulkan's devices): Vulkan Video has no VC-1,
  no VA-API driver was seen to decode it exactly, and NVDEC decoded the Advanced profile
  stream tried exactly, so on a machine whose only video GPU is NVIDIA's it is the one way to
  a VC-1 picture. The Simple and Main profiles stay refused under `auto` (status 4, before
  anything is written), as NVDEC decodes their P pictures otherwise than a software decoder
  (`gpu-vc1-decode.md`); `--api nvdec` still takes them. Decided 2026-12-30: the processor
  decodes VC-1 (`vc1-cpu-decoder.md`), so `auto` sends the Simple and Main profiles there
  instead of refusing them, and the Advanced profile too wherever NVDEC isn't used. The other codecs keep their order
  under `auto` but beside NVENC (below): Vulkan Video first, and no NVDEC taking over part way,
  which `gpu-decode` does for AV1 and segments already written don't allow.
  Each picture's time is its frame's presentation time in the file: the decoders tag the units
  of each frame read, and every picture put out carries its frame's tag (`Frame::tag`), through
  Vulkan Video's, VA-API's and NVDEC's decoders and the processor's alike.
- **VC-1 through NVDEC is timed by place.** Matroska stores VC-1 as it stores video from AVI
  files, and ffmpeg writes such a track's timestamps in decoding order and reads them as
  decoding times (`docs/observations/transcode-nvdec.md`), so a frame's timestamp isn't its
  picture's time. Decided 2026-12-18: the VC-1 front end tags each picture with the frame that
  stands in decoding order where the picture stands in output order
  (`pieria_gpu::decode::vc1::Stream::tag_by_place`: for a B picture the frame before it, for an
  anchor the frame before the next anchor), and the picture takes the time at that place among
  the timestamps sorted. An anchor and the B pictures stored behind it say which kind the
  timestamps are, as those B pictures are shown before it: where a B picture's timestamp is
  before its anchor's they are presentation times, and a place's time is the one sorted
  there; where it isn't they are decoding times a frame ahead, and a place's time is the next
  one, the last picture's running on by the last interval. A timestamp that steps back
  elsewhere decides nothing. The track's frames are read for this without a GPU, with the
  decoders' own front end: up to 120 before decoding starts, and where those hold no B picture
  the rest as they are decoded, until one comes. Until then the timestamps are taken as the
  pictures' own, which is what both kinds are without B pictures; decoding times seen later
  move the pictures after that point a frame on, never back.
- **A later run of such a file starts a keyframe earlier.** Decided 2026-12-18: where the
  timestamps read from the keyframe at or before the segment's start are decoding times,
  reading starts at the keyframe before it (`transcode::vc1::start_keyframe`), or at the
  file's start where there is none. That keyframe is shown after the B pictures stored behind
  it, which need the anchor before, and maybe after the segment's start; the keyframe before
  is shown by the time this one is decoded. So every picture from the start on is decoded,
  and the run makes the segments a run from the start makes, at the cost of one more group of
  pictures decoded and left out. VC-1 through VA-API keeps each frame's own timestamp.
  Known limits: burned-in subtitles' times on such a later run weren't checked; and NVDEC's
  first AV1 or VP9 picture, and H.265's where none is reordered, is processed before its device's name is known, so the Vulkan
  device is then the only NVIDIA one, and a machine with two NVIDIA GPUs is refused processing
  for those codecs (VC-1's first picture is put out after its decoder is open).
- **NVDEC's pictures are processed on the same GPU's Vulkan device.** NVDEC copies each picture
  out to host memory, as `gpu-decode` has it do. Where pictures are processed (scaled,
  tone-mapped, a depth changed, subtitles burned in), each goes from there through the picture
  shader on a Vulkan device of its own queue (`pieria-gpu`'s processor for pictures from the
  host), and comes back to host memory, where the encoder takes it as it takes every decoder's
  pictures. Up to three pictures are on that queue at once (`gpu-shaders.md`), so the next one
  decodes while the GPU works. The Vulkan device is the NVIDIA one of the name CUDA gives the
  decoder's, else the only NVIDIA one; with none, or two that can't be told apart, the run is
  refused (status 4) rather than moved to another GPU. `--encoder auto` after NVDEC likewise
  stays on the Vulkan device of the decoder's name. Decided 2026-12-18: the host copy, not
  memory shared between CUDA and Vulkan. It adds no `unsafe` and leaves NVDEC's copy out and
  the processor as they were, and its files are byte for byte the Vulkan route's where both
  decode a stream. Its cost was measured (`docs/benchmarks/2026-12-18-transcode-nvdec.md`):
  VC-1 at 1080 rows without processing takes ffmpeg's time (1.66 s against 1.69 s for 29 s)
  and less memory with NVENC; scaled to 720 rows it takes 2.20 s against ffmpeg's 1.70 s and
  408 MB against 260 MB, 0.74 ms a picture going to the shader and back, which is below the
  speed rule (`speed-and-memory.md`). Sharing memory wasn't built: it needs Vulkan memory
  exported and imported through CUDA calls not declared here, new `unsafe` in two crates; the
  measurements say it could win back at most those 0.54 s unless the decoder's copy to the
  host goes too.
- **For NVENC, NVDEC's pictures stay on the GPU.** Decided 2026-12-28: with `--api nvdec` and
  `--encoder nvenc`, NVDEC's pictures aren't copied to host memory where nothing is done to them,
  or only what NVDEC and one small program of Pieria's do there: a smaller size, to 1080 rows' 480
  at the least, and 8 bits of 10. Everything else (tone mapping, a matrix, subtitles, a filter
  named, a larger or much smaller size, an odd one, fewer bits of full-range video) goes through the
  shader as above. It is ffmpeg's time or less, but for the first run on an idle GPU, which costs
  ffmpeg more, in 70 % of its memory or less
  (`docs/benchmarks/2026-12-28-transcode-nvidia-kept.md` and
  `2026-12-28-transcode-nvidia-h264-h265.md`); `nvdec.md` says how.
- **Beside NVENC, `auto` has NVDEC decode first.** Decided 2026-12-28: with `--encoder nvenc`, no
  `--api` and no `--device`, AV1, H.264, H.265 and VP9 in 4:2:0 are decoded through NVDEC where their
  pictures can stay on the GPU as above. It takes less time than Vulkan Video decoding for NVENC does, and
  half to two thirds of its memory. MPEG-2 joined them on 2026-12-30 (below). Where NVDEC refuses the stream or fails before anything is written,
  the run starts again as `auto` settles it otherwise, which cost 0.4 s where measured; after that a
  failure is the run's, as on every route.
  A single late segment takes longer than through Vulkan Video (0.65 s against 0.54 s measured), still
  less than ffmpeg. Whatever needs the shader keeps its route, as nothing is won there, and so does a run
  with `--device`, which numbers Vulkan's devices under `auto`.
- **MPEG-2** (Decided 2026-12-24: from Matroska, transport streams and program streams, in 4:2:0) is
  decoded by `pieria-mpeg2` on the processor, or under `--api auto` through VA-API beside a VA-API encoder
  (Decided 2026-12-25, below), or NVDEC (Decided 2026-12-30, below); `--api vulkan` or `vaapi` with it is refused. The encoder is
  settled before decoding starts, as for the other codecs decoded on the processor. Each frame is
  encoded once, at its own time in the file: `repeat_first_field`, which `pieria decode` follows,
  adds none. A frame coded as two fields is one picture at its first field's time, whether the file
  holds both in one packet or each in its own.
  Interlaced frames go out with their two fields woven, as they are stored, unless
  `--deinterlace marked` has them made whole (Decided 2027-01-01, `deinterlacing.md`).
- **MPEG-2 stays on a VA-API encoder's GPU** (Decided 2026-12-25). Where the encoder is VA-API's, its
  render node's driver is one MPEG-2 was tried on, and it decodes a Simple or Main profile stream of
  that size and does the scaling and change of depth asked for, then it decodes, and the pictures stay
  on the GPU. That is settled before anything is written, by opening the decoder and the video
  processing for the size and depth wanted; the processor decodes wherever the answer is no. Another
  encoder takes its pictures from host memory, so the processor goes on decoding for it. `--api vaapi`
  stays refused: nothing needs to force it.
- **MPEG-2 stays on NVENC's GPU** (Decided 2026-12-30). With `--encoder nvenc`, no `--api` and no
  `--device`, NVDEC decodes the Main and Simple profiles in 4:2:0 where its pictures can stay on the GPU
  as above, because decoding them on the processor and copying them to the GPU took more memory and
  processor time than ffmpeg does. `--api nvdec` has it decode them for any encoder. MPEG-1 and every
  other profile stay on the processor under `auto`, and are status 4 with `--api nvdec`. The profile is
  read before decoding starts, so what decodes is settled by then; where NVDEC still refuses the stream
  before anything is written, the processor decodes it from the start. A damaged stream finishes, as on
  the processor: `nvdec.md` says how its pictures are mended first. Seek-bar previews, black-frame scans
  and `gpu-decode` go on decoding MPEG-2 on the processor.
- **Drivers MPEG-2 was tried on** (Decided 2026-12-25), as for VP9 (`gpu-vp9-decode.md`): Intel's iHD
  alone. A driver may round the inverse DCT differently from `pieria-mpeg2`, as H.262's Annex A allows
  (`docs/observations/vaapi-mpeg2.md`), so what another makes of a stream is known only once it was
  compared. Until then the processor decodes there. To add one: run the MPEG-2 tests of
  `pieria-vaapi` and `pieria-cli` that need a GPU, compare its frames as that document does, and add
  the start of its description (`vaQueryVendorString`) to `MPEG2_DRIVERS` in
  `gpu_decode/vaapi.rs`. Where an encoder names no render node, every driver there that decodes MPEG-2
  must be one of them.
- **Scaled MPEG-2 changes size at a QP.** The driver scales it now, not the picture shader. At the
  same QP two films came out 2 to 10 % smaller at 720 rows and up to 32 % larger at 360, and a noisy
  test pattern 14 % larger and three times as large (`docs/observations/vaapi-mpeg2.md`): the driver
  aliases fine detail, which takes more bits.
- **MPEG-2's pictures decoded on the processor are processed on the encoder's GPU.** The picture shader runs on Vulkan
  devices, and takes pictures from host memory, as it does NVDEC's. So under `--api auto` an
  MPEG-2 picture goes from the processor to the shader, comes back to host memory, and goes to
  the encoder. The Vulkan device is settled before anything is written: the encoder's own under
  Vulkan Video, the one at the render node's place on the PCI bus under VA-API, the one NVIDIA
  device under NVENC, and the first GPU where the encoder is left to choose its device. None is
  status 4, rather than another GPU or the processor's own Vulkan device. The step is not tied to
  the codec: it takes NV12 or P010 from any decoder on the processor. H.264 of 9 and 10 bits uses
  it too (decided 2026-12-25), as an H.264 output is of 8 bits; 9-bit pictures go in as the
  10-bit ones P010 makes them. `--api cpu` with processing for a GPU's encoder stays refused
  (status 2) for every codec.
- **What no GPU here decodes, the processor decodes** (Decided 2026-12-27): under `auto`, with no
  `--device`, H.264, H.265 and AV1 go to the processor where no Vulkan device lists the codec's
  decoding and, for H.264 and H.265, no VA-API driver does either (VA-API's AV1 decoder isn't
  written yet, so a driver that lists it changes nothing), and VP9 where no driver it was seen to
  decode exactly through does what is asked (`vp9-cpu-path.md`, decided 2026-12-28). Such a run ended with status 4 before. The
  encoder is settled before decoding starts, as for everything the processor decodes. Where the job
  asks for another size or bit depth and nothing else, and the encoder is VA-API's, its driver does
  that: each picture is copied into a surface on the encoder's display, processed there and lent to
  the encoder (`gpu-vaapi.md`). Anything else at 8 bits is done on the processor, as beside its own
  encoder, but tone mapping goes to the encoder's Vulkan device while there is one, and so do 10
  bits put out. A named interface or `--device` still ends with status 4, and MPEG-2 and the H.264
  no GPU takes are processed where they were.

  This was measured for 10-bit AV1 of 1920x818 to 720 lines of H.264 on the low-power x86-64 machine
  (`docs/benchmarks/2026-12-27-av1-decoded-on-the-processor.md`): copying the pictures up and
  scaling there took 5.7 s, scaling on the processor 6.8 s, the picture shader 7.3 s, and all of it
  on the processor 12.0 s. ffmpeg took 4.9 s, so this isn't as fast as it yet: Pieria's
  AV1 decoder takes 2.3 times ffmpeg's processor time on this stream, and alone nearly as much as
  ffmpeg's whole job.
- **Pictures stay on the GPU between VA-API's decoder and encoder** (Decided 2026-12-25): where both
  are on one render node, the encoder takes the decoder's surface (`gpu-vaapi.md`,
  `gpu-vaapi-encode.md`), up to eight lent at once. Everything else crosses in host memory as
  before: another GPU, another encoder, and any picture the decoder or the encoder can't share.
  Which it is, is settled picture by picture, so nothing has to be known before writing, and the
  output is the same either way but for what lies outside the crop: what a decoder wrote there, or
  the driver's processing.
  Under `auto`, where no Vulkan device decodes the H.264 or H.265 stream, `--height` and 10 bits to
  8 go through VA-API's video processing, if a driver lists it on the node that decodes; such runs
  were refused before (status 4). VP9 that Intel's driver decodes goes the same way (decided
  2026-12-28). Tone mapping, burned-in subtitles and Dolby Vision still need
  Vulkan. `--api vaapi` with processing stays refused (status 2). A driver that lists the
  processing and then refuses it fails at the first picture, before anything is written (status 4).
  A driver may also fail later, when a picture is waited for. If nothing has been written, the run
  starts again with its pictures copied, and if the driver fails that too it is status 4, so the
  host can take another tool. Once something has been written it is status 5 with the driver's
  answer, as for any run that stops part way.
- **Transport streams** (`.ts`, and `.m2ts` with its arrival times): H.264, H.265 and MPEG-2, read with
  `pieria-ts` a PES packet at a time, a packet without a time belonging to the picture before it.
  The timeline is the file's own clock, unwrapped from its earliest time, as `pieria probe`
  gives keyframes on it: it doesn't start at zero, and `--starts` name times on it. There is
  no index, so a run from a later segment finds its keyframe by halving the file on its times
  and reading back from there, 4 MiB at first and twice as much each time none is found, rather
  than reading everything before it. It starts only at a keyframe that has the sequence's headers
  with it: a stream may give them once, and then every run reads from the start. A packet may hold
  several pictures and gives the first alone a time. The rest could be timed only by guessing, so
  the second picture of a packet stops the run with status 4. That is seen only once it is
  decoded, so files may have been written by then. Copying the audio is refused: its frames don't
  start with the packets, and only `pieria remux` cuts them out yet (`remux.md`).
- **Program streams** (Decided 2026-12-25: `.mpg`, `.vob`): MPEG-1 and MPEG-2 alone, its frames cut out and
  timed as `program-stream-jobs.md` says, so several in one packet are no trouble here. The
  timeline is `pieria probe`'s and `pieria keyframes`'. A later run finds its keyframe by halving
  the file on its packs' clock references and reading from 5 seconds before the segment, further
  back until a keyframe with a sequence header comes. Such a keyframe is only taken once its time is
  known to be the one the full run gives it: stated, or counted from a stated one at a known rate.
  A clock that starts again is refused as a transport stream's is, though the reader carries its
  timeline on across the join: the sound and the pictures of a part needn't end together. That is
  seen where the reader sees it (`program-stream.md`), before anything is written, or else once
  pictures stay behind the ones before them, as below. Lost audio is filled in as below, by the
  times of the packets. Copying the audio is refused. A program stream's packets have no fixed place,
  so in a damaged file a later run may take for a pack what the full run reads as a packet's data;
  only in an undamaged one are its pictures sure to be the full run's.
- **A transport stream's clock** (Decided 2026-12-25) must rise from the file's start to its end.
  Where recordings are joined it can start again, and the run stops with status 4. `pieria
  keyframes` and `pieria probe`, where the host's `--starts` come from, give such times as they're
  stored, so a timeline carried on across the jump would match no start. Sixteen places of the
  file and its end are looked at before anything is written, whichever segment the run starts at;
  a jump that they don't show stops the run at the first picture shown over 2 seconds before the
  latest one, or the fourth in a row shown before it, or a later run where it's looking for its
  keyframe. Fewer aren't a jump: where a packet with a picture's header is lost, the I- or
  P-picture the decoder held back for it comes out after B-pictures shown later. Such a picture is
  placed half a picture after the one before it, so times never fall and those after it keep
  theirs. A later run that reads only what comes
  after a jump none of these show isn't stopped. A clock that jumps forward past a whole
  segment is status 4 too.
- **Lost audio** (Decided 2026-12-25): the audio starts at its first time in the file, a transport
  stream's at its first stated one even where that packet doesn't decode, and each block's own time
  is then followed, in every container that gives them. A gap of more than 10 ms is filled with
  silence, and samples more than 10 ms early are dropped as far as they overlap what went before.
  Less is taken for rounding: a tick, or Matroska's millisecond. 10 ms is under one frame of the
  usual codecs (10.7 ms for DTS), so one lost frame shows. Counted samples alone would leave the
  sound out of step from the first lost packet to the end. Where a codec's frames all last the
  same, a gap leads to the start of a frame, which its time names exactly.
  One time may be wrong. A move of more than half a second waits for the next time to bear it out,
  with at most a second of sound held back, and silence stops a second past the video's end. Sound
  whose times fall more than 2 s behind what was handed on, twice in a row, is status 4: its
  recording started again, and its pictures would be paired with the other's sound. A wrong time
  within half a second still moves the sound until the next.
- **Frames without a decoding time**: H.222.0 lets one be left out only where a frame is decoded when
  it's shown, but some muxers never give any, and B-pictures' times then fall. Until a stream gives
  one, a later run takes times up to 2 s back, for up to 16 frames in a row, for reordering and no
  jump.
- **The pixels' shape** (Decided 2026-12-25) is kept as Melete's ffmpeg commands keep it:
  `scale=-2:H` with no `setsar` leaves the display shape as it was, so 720 × 576 of 64:45 becomes
  600 × 480 of 64:45, and a width rounded to an even number is made up for (1920 × 1080 to 854 ×
  480 gives 1280:1281). It's written in H.264's and H.265's VUI by every encoder, in a `pasp` box
  in MP4 and fMP4, and as Matroska's display size where the source has none. Matroska's display
  size counts before the stream's own shape. Square pixels, and those nobody gave a shape, are
  left unsaid.
- **A picture size, pixel shape or bit depth that changes** part way (Decided 2026-12-25) stops the
  run with status 4 on every encoder; the segments before it stand. The size and shape are the
  source's, read from the headers each picture is coded under, as scaled pictures all come out of one
  size. The shape is compared only where the container doesn't give one, and for H.264, H.265, MPEG-2 and
  MPEG-4 Part 2; VC-1's headers aren't followed.
- **AVI**: H.264, H.265 and MPEG-4 Part 2, with the presentation times worked out as `avi-copy.md`
  says, as AVI stores none, and the headers from the stream's setup data or its first keyframe.
  Its audio becomes AAC, FLAC or ALAC, or is copied, as from Matroska. Decided 2026-12-25: it
  starts at its stream's `dwStart`, and later sound is placed by the count of samples or frames
  (`audio-decoding.md`), as AVI gives no times: frames that don't decode leave silence for as
  long as they're found to have lasted.
- **ASF** (Decided 2026-12-29): video in every codec taken here, shown when `asf-reader.md` works out, as ASF
  stores when frames are decoded. Its audio is taken as from Matroska: PCM, MPEG audio, AC-3, DTS and AAC.
- **Segments**: segment n holds the pictures shown from its start to the next segment's; its first
  picture, the first shown at or after its start, is encoded as an IDR picture, so every segment
  decodes on its own and a run from a later segment makes the same segments (with the audio's
  bytes allowed to differ, as **Audio** says). That run reads from
  the last keyframe shown at or before its start and leaves the pictures before the start out.
  The segments are MPEG-TS or fMP4 by `--format` (MPEG-TS for H.264 and fMP4 for H.265 unless it
  says), written by `pieria-ts` and `pieria-fmp4` as `pieria remux` writes its segments: under a
  temporary name renamed once whole, and listed in `segments.m3u8`, each as long as its pictures.
  Times stay on the file's timeline, moved on by `--offset-ms` (and 1.4 s more in MPEG-TS, as
  ffmpeg's muxer adds). fMP4 can't hold a time before zero and the AAC encoder's first frame
  starts 1,024 samples before the audio, so fMP4 with audio needs `--offset-ms` of 1,000 or
  more (Melete gives 10,000) and is refused below that (status 2), before anything is written.
  A segment no picture falls in fails the run (status 5), as `remux` fails one, since the host
  waits for every segment its starts name; one past the end of a file cut short is left out
  (`docs/decisions/files-cut-short.md`). A segment is written only once it's whole: the
  decoding side says when the stream has ended, and where it stops without saying so (a read
  or decode error) the segment it was in is neither written nor listed, and the list isn't
  ended. Starts further than 2^53 ns (about 104 days) from zero are refused with status 2: segment
  times are written as seconds in 64-bit floats, exact only below that.
- **Encoding** a segment at a time behind one interface (`transcode/encoders.rs`): Vulkan Video's
  H.264 encoder and its AV1 (8 and 10-bit), VA-API's H.264 and H.265, and NVENC's H.264 and H.265
  (8 and 10-bit). AV1 is encoded only when `--encoder` names Vulkan Video's encoder, until it
  has been proven in use (`vulkan-av1-encode.md`), or the processor's (`cpu`, below); `auto`, `vaapi`
  and `nvenc` refuse it (status 2). A call of Vulkan's AV1 encoder takes at most
  128 pictures, so a longer segment gets another key frame part way, and without `--qp` or
  `--bitrate` it's VBR at a quarter of the bitrate its picture's level allows, which claims that
  level and keeps to it (`vulkan-av1-encode.md`). With `--encoder auto`, Vulkan
  Video,
  then VA-API where Vulkan Video can't take the settings (a constant-QP-only driver, a level too
  low), both only on the GPU that decoded the stream: Vulkan's decoding device by its number
  (two cards may share a name), then matched by its place on the PCI bus, a render node's read
  through its device number rather than its name, which a container may have mapped onto
  another GPU's (`transcode/placement.rs`): on a machine with two GPUs, `auto` never wakes the other one, and
  a refusal there is status 4. NVENC only when asked, as stored copies use it and live segments Vulkan Video
  (`docs/decisions/nvenc.md`). NVENC starts a segment where the caller says (`push_idr`) and hands
  over every picture at a segment's end (`flush`), which it can only without lookahead. Another
  encoder joins by implementing the interface; the command and its outputs don't change. A
  segment longer than one call takes (32,768 pictures) gets another IDR picture part way.
- **Encoding on the processor** (Decided 2026-12-26, for H.265 2026-12-28): `--encoder cpu` encodes
  H.264 at 8 bits with `pieria-h264enc` (`h264-cpu-encoder.md`) and H.265 at 8 and 10 with
  `pieria-hevcenc` (`hevc-cpu-encoder.md`), whatever decodes, and AV1 at 8 and 10 (below). `auto` takes it only where no GPU's
  encoder is usable: after decoding on the processor where none opens for the settings, and after a
  GPU's decoding where that GPU has none that does and no other GPU lists one. It never takes it
  where `--device` names a GPU. Settings the encoder doesn't take are refused (status 4)
  before anything is written. Everything below holds for each encoder unless it names one.
  - **AV1** (Decided 2026-12-30) is `pieria-av1enc`'s (`av1-encoder.md`) at its preset `LIVE`,
    the fast search with its choices weighed (preset 5 at first, whose pictures fell apart in
    dark scenes), with the deblocking filter and CDEF and with CDFs carried from picture to
    picture. Pictures of 500,000 samples or more are split into two columns and two rows of tiles, by their
    size alone, so that a run's bytes are the same on any number of threads.
    Pictures are coded in groups of 2 (Decided 2026-12-31), the second first and hidden and the first
    between two others, so a picture's bytes come up to three groups after it; units are still in the
    order shown, each with one picture, and a segment starts with a key picture as before. A picture
    decoded on the processor is read where the decoder has it. It takes odd sizes. It has to be named:
    `auto` refuses AV1, as at equal bytes this encoder's pictures score lower than SVT-AV1's by luma
    SSIM. It meets the speed rule (`docs/benchmarks/2026-12-31-av1-live-speed.md`).
    `--bitrate` is held on average, with `cbr` as with `vbr`: the encoder has no cap, and the rate
    counts only for the level claimed. `--qp` is the quantizer index, 1 to 255: 0 would be
    coding without loss, which it doesn't do.
  - `--bitrate` with `cbr` caps the stream at the rate itself and with `vbr` at twice that, as the
    GPU encoders are asked, over a decoder's buffer of two seconds of the rate, which is what a
    host asks libx264 for with `-maxrate` and `-bufsize`. A host that caps at the rate itself
    (`-maxrate` the rate, `-bufsize` twice it) wants `cbr`: `vbr` holds only the average to the
    rate, and hard parts may take twice that. `--qp` is P pictures' quantiser.
  - `--quality` codes H.265 to a constant quality without a cap, for the job that shrinks files.
    It needs `--encoder cpu` and `--codec h265`: no other encoder here has such a mode, and `auto`
    would take a GPU's. It takes more time than a rate does for the same pictures.
  - `--speed live` (Decided 2026-12-30) has H.265 made as fast as it is played on a slow processor,
    for about a tenth more bits at the same VMAF, and twice that at 1920x1080
    (`hevc-cpu-encoder.md`). It needs `--encoder cpu`, `--codec h265` and `--bitrate`. Without it,
    or with `--speed usual`, streams are what they were: a host that knows somebody waits for the
    pictures asks for it, as the command can't tell.
  - **A whole file's key pictures are at most six seconds apart, counted from the last one** (Decided
    2026-12-28, for H.265). Its encoder starts a new scene with a key picture, except at a constant
    quantiser. Asking for one every six seconds on the clock besides gave a film clip 13 where 10
    do, and cost it 1.7 % of its bytes at 8 bits and 2.5 % at 10. Segments keep their starts, as the
    host's playlist names them. H.264's encoder doesn't say where it made one, so its files stay on
    the clock.
  - **One encoder runs the whole job.** Ending it with each segment, as the GPU encoders' calls end,
    would empty it: twelve pictures wait in its look ahead, and its threads work down several
    pictures at once. A segment's first picture is asked for as a key picture instead, and the
    stream is cut where that one comes out. No picture is predicted across a key picture, so all of
    a segment's pictures come out before it, though not in the order shown; a picture out of its
    place fails the run. The rate and the buffer then hold over the whole run, not only within a
    segment.
  - **A later run (`--from`) makes the same cuts,** with the same pictures at the same times and the
    same parameter sets, so its segments play after another run's. H.265's B pictures may be put
    elsewhere between the others. At a bit rate its bytes differ, as
    it can't know what the pictures before it cost, and so does what is in a decoder's buffer where
    the two runs meet. As with every encoder's later run, a transport stream's continuity counters
    start over there: ffmpeg notes a corrupt packet and shows every picture.
  - **A stream says what its pictures are** (`setup/described.rs`), at every key picture: in
    its VUI the colour codes and range the output's container is given, and where chroma lies when
    the source says other than left; and while the pictures stay PQ or HLG, the mastering display
    and the content light level (MaxCLL and MaxFALL) as SEI messages. They come from the source's
    first keyframe (SEI, or AV1's metadata), else its container (`mdcv`, `clli`, `SmDm`, `CoLL`,
    Matroska's `MasteringMetadata`), read from the file's start whatever segment the run begins with,
    so every run writes the same. Tone-mapped pictures say BT.709 and no light. A display with a
    value missing is left out. H.264's says the colours, range and chroma's place too (Decided
    2026-12-29): a transport stream has nowhere else for them, and MP4 none for the range alone, so
    full-range and HLG pictures were shown wrong. At 8 bits it says nothing of HDR10. Of a GPU
    encoder's output the same is said (Decided 2026-12-29), put in afterwards
    (`transcode/units/saying.rs`): its sequence parameter sets are written again with these fields
    and every other bit as it was, and H.265's key pictures get the SEI messages. One place then
    serves Vulkan, VA-API and NVENC, and no driver is asked for something new. A set Pieria can't
    read stays as the driver wrote it. A GPU's AV1 stream still says nothing; its container does. The
    processor's says the colours, range and chroma's place in its sequence header, and the light in
    metadata OBUs in every key picture's unit (Decided 2026-12-30), as a stream taken out of its
    container has them nowhere else.
  - **The container gives the light too** (Decided 2026-12-29), whichever encoder ran: `mdcv` and
    `clli` boxes in MP4 and fMP4, `MasteringMetadata`, `MaxCLL` and `MaxFALL` in Matroska where the
    source's own `Colour` lacks them. Players that set the display up before they decode read it
    there.
  - **B pictures** are stored in the order they're coded in (`transcode/order.rs`). In segments,
    each picture is decoded at the time shown in its turn, less a delay that holds for the whole
    run: the two pictures a decoder holds back, at the stream's frame rate, and a millisecond for
    times rounded to one. So every offset from decoding to showing is zero or more, presentation
    times stay the source's moved on by `--offset-ms`, as subtitles and playlists count on, and no
    edit list is needed. Signed offsets, tried first, are played late by ffmpeg, which moves the
    whole track on by the largest one below zero.
    - *Uneven pictures:* where the ones held back are shown further apart than the delay, those that
      must be decoded before a picture is shown share the time there is until then. The times hang
      on a segment's own pictures and the run's settings, so a run from any segment writes the same
      ones, and none goes back at a join.
    - *Without room for the delay* it is as long as there is room for, down to none, and the
      pictures after the first share the time in the same way; nothing moves when they are shown. In
      fMP4 the room is `--offset-ms`, as no time before zero can be written; in MPEG-TS it is
      500 ms, of the 1.4 s its times start at, 0.7 s of which its clock runs ahead.
    - *Checked* with a clip of flashes and beeps at 24 frames a second, and one that drops from 30
      to 5, from the first segment and from a later one. ffmpeg shows every flash with its beep in
      fMP4 and MPEG-TS with `--offset-ms` 1,000 and 10,000, from the init segment and segments
      joined, and MPEG-TS at 0 too. With 10,000, Chromium's Media Source Extensions, which ignore
      edit lists, join the segments into one range and show each flash at its time, and so does
      AVPlayer, which honours edit lists, in HLS; AVPlayer's sound wasn't measured. AVAssetReader,
      given the segments joined into one file, starts each track at its own first decoding time
      instead, and so shows the video late by the delay.
    - *A scene that starts within a segment* starts with a key picture, but `pieria-fmp4` writes no
      fragment that names one after its first, so in fMP4 it is stored as any other picture.
    - One MP4 file's offsets are moved on until none is below zero, and its edit list makes up for
      it, as ffmpeg writes one. Matroska's blocks carry the time shown alone.
  - **Scaling, another bit depth, another matrix and burned-in subtitles** are done on the processor where it decoded
    (`processor-scaling.md`), so `--api cpu` takes them beside `--encoder cpu`. At 10 bits it keeps
    colours, so `--matrix` and `--tonemap` with `--depth 10` take a Vulkan GPU. Tone mapping goes to
    the first Vulkan GPU, with everything else asked for, and without one is done on the processor
    too. A machine with no GPU interface decodes on the processor under `auto` though pictures are
    processed, for what the processor encodes.
  - **Threads:** the decoder takes its own number, as many as the processors that are free, and the
    encoder one for each processor, and the system shares the processors among them. On four cores
    that keeps them 98 % busy, and no other split was faster: a decoder on two to eight threads took
    the same time and on one a third longer; an encoder on three took no less, and on six or eight 4
    to 7 % more (`docs/benchmarks/2026-12-26-transcode-on-the-processor.md`).
- **Containers**: each segment's pictures become samples of 4-byte-length NAL units with the
  parameter sets taken out into the stream's record (`avcC`, `hvcC`), which must stay the same
  for every segment. AV1's become one sample per temporal unit without its temporal delimiter,
  the sequence header left in key frames' samples (a sync sample must hold one) and taken into
  the record (`av1C`, or Matroska's `CodecPrivate` for `V_AV1`), as the AV1 Codec ISO Media File
  Format Binding and Matroska's AV1 mapping lay them out; MP4 and fMP4 then name the `av01`
  brand, as that binding requires and ffmpeg writes it. fMP4 counts video in 90 kHz ticks, each
  picture lasting until the next, and its sample description gets a `colr` (`nclx`) box: BT.709
  for tone-mapped pictures, otherwise the source's description with any `--matrix` change.
- **Audio**: decoded with `pieria-audio` from the stream's start on a thread of its own, the
  samples before the first segment's start dropped, folded down and compressed as `pieria
  convert` does (`--levels`, `--compress`), resampled where the rate isn't one of AAC's, and
  encoded to AAC LC at `--audio-bitrate` (192 kbit/s up to two channels and 384 above, Melete's
  defaults). The stream's first sample is shown at its first Matroska block's time, or in MP4
  where its track's leading empty edits end (`pieria-audio` decodes from the first edit that
  shows media, and the video's times include its own edits); each AAC frame 1,024 samples before the audio it carries, as ffmpeg's encoder
  times them. A segment holds the frames shown before the next segment's first picture.
  Decided 2026-12-19: a run from a later segment shows its frames at exactly the full run's
  times, on the full run's grid of 1,024 samples counted from where the full run's audio starts,
  and adds no priming frame of its own; its frames' bytes may differ from the full run's. It
  encodes a run-in of 512 to 528 frames (about 11 s at 48 kHz) before its segment's start and
  leaves those frames out. Its encoder starts on a frame of the grid whose number is a multiple
  of the encoder's 16-frame batch, numbered as that frame (`Encoder::numbered_from`), so its
  frames are planned in the same batches and given the same shares of the bit rate; a resampler
  starts on one of its FFT blocks counted from the first segment's start (`Resampler::blocks`),
  and the resampled samples before the encoder's first frame are dropped. Why: encoding
  everything from the first segment's start gives the full run's bytes, but made a seek an hour
  in wait 12.1 to 12.3 s for its first segment's audio; with the run-in it waits 1.2 to 1.3 s,
  nearly all of it decoding from the stream's start, and the run-in's own work doesn't grow with
  the segment. A frame's bytes follow from the encoder's saved bits and average entropy, the
  compressor's gain and the resampler's state; a run-in brings them to the full run's, but the
  saved bits only when the audio happens to let them meet. Over 800 starts in stereo
  (`docs/benchmarks/2026-12-19-audio-run-in.md`), 512 frames gave the full run's frames, so its
  decoded audio, from 794 on. The other 6 were all on noise bursts: at 48 kHz, 62.7 dB under the
  full run's own coding error over the 3 s after the start; resampled from 50 kHz, at most -15.7
  dBFS at peak and -51.5 dBFS RMS. 1,024 frames did barely better (798), 256 clearly worse
  (778). 5.1 meets less often (99 of 160 starts), its differences at 48 kHz at worst 19 dB under
  the full run's coding error. The run-in also settles `--compress` with releases up to 2 s
  (Melete's is 250 ms), not with 9 s, the most it takes: then most starts differ, by up to -20.8
  dBFS. A later run past the audio's end writes its segments without audio, as a run from the
  first segment does, rather than being refused. Decided 2026-12-27: such a run reads the sound
  from a second and a half before its run-in, found as for audio without loss (below), and for more
  codecs: AAC, AC-3, E-AC-3, MP1 to MP3 and Opus in Matroska, WebM, MP4 and QuickTime too. Why:
  decoding from the stream's start still made a run wait longer the later it began. These decoders
  settle within the second they're given. What a decoder makes up by itself, such as the noise AAC
  and AC-3 can ask for, isn't the full run's there; frames of sound encoded with loss needn't be
  the same bytes, only shown at the same times. AC-3 and the rest in AVI and ASF, Vorbis, and transport and
  program streams are still decoded from their start. The first pictures are encoded while the
  sound's run-in is; only writing the segment waits for it. A run numbers its fMP4 fragments and
  counts its MPEG-TS packets from its own first segment, so a later run's segments carry the same
  pictures and audio times in files that differ in those counters.
- **Audio without loss** (`--audio-codec flac|alac`, in fMP4 or MP4): decoded, cut, folded down
  and compressed as for AAC, then encoded as `pieria convert` does: integers of up to 16 bits as
  16, wider ones and floats as 24 (ALAC keeps 32-bit integers whole), at the source's rate. Frame
  k holds the samples from 4,096 × k after the full run's first, and depends on nothing but its
  samples and, in FLAC, its number, which a later run's encoder starts from
  (`pieria_flac::Encoder::numbered_from`): a later run needs no run-in, and its frames are the
  full run's byte for byte. Only `--compress` needs one, for the compressor's gain; it's as long
  as AAC's in samples. Decided 2026-12-25: such a run starts reading a second before what it needs,
  found through Matroska's cues, MP4's sample tables or AVI's index, for FLAC, ALAC, PCM, WavPack, TrueHD and
  DTS. From the stream's start, a seek 27 minutes into six channels of TrueHD waited 13.9 s for
  its first segment, and now waits 0.13 s. The sample a block starts with is worked
  out from its times alone, so that a later run is told what the full run is, across gaps too: at
  once where frames last longer than the times may be off, and otherwise once two quarters of a
  second of them agree. Where they don't by the run's first sample, as after a gap of part of a
  frame, it's decoded from the stream's start. Other codecs,
  transport and program streams, ASF and AVI's audio counted in bytes other than PCM are still decoded from the start. The STREAMINFO and ALAC's configuration are written before the audio, so
  the sizes and the MD5 they can carry are left unknown.
- **Copied audio** (`--audio-codec copy`): the frames as the file stores them, read, timed and
  described by the code `pieria remux` copies audio with (`pieria_remux::AudioCopy`), so a segment
  carries the audio packets ffmpeg's copy gives it, at the same times. `--starts` name times
  pictures are shown at, and the pictures encoded here are decoded in that order, so a frame
  belongs to the segment whose first picture is the last shown at or before the time stored for
  it, where `remux` compares with a keyframe's decode time. The frame before the first picture, an
  encoder's priming, goes in the first segment, as there. Two things differ from `remux`. A run
  from a later segment reads the track from the file's start, so its times, counted in samples,
  are exactly the full run's, where `remux` counts afresh from the later keyframe; the cost is
  reading the file up to there. And an fMP4 fragment starts at its first frame's own time, not
  where the last fragment ended, for the same reason: at most a tick of the file's clock (1 ms for
  Matroska) apart. In a whole MP4 file nothing is taken for priming but what's stored before the
  first picture. `--channels`, `--levels`, `--compress` and `--audio-bitrate` don't go with a copy,
  nor a bit rate with FLAC or ALAC (status 2).
- **Threads**: the calling thread reads (with a reading thread of its own) and decodes, a second
  thread encodes, a third writes what it put out, and a fourth converts the audio. Every picture of a
  segment is out of the encoder before the segment is written, so on one thread the GPU's encoder
  stood still meanwhile. One segment (or call's part of one) at most waits to be written or is being
  written while the next is encoded. For FLAC and ALAC the audio's thread sends the
  frames on in order, a thread of its own decodes and two encode a frame each: decoding six
  channels of TrueHD and encoding them on one thread took longer than ffmpeg does. Pictures cross
  as host memory, up to four ahead of the encoder, or as surfaces where both sides are VA-API's on
  one GPU, up to two ahead. An encoder that copies a picture from memory of its own (VA-API's,
  NVENC's) takes the picture's buffer in exchange for its last one, rather than copy it twice.
  A segment's samples are the one copy of it held while it's written: the encoder's output is
  let go once split into them, and MPEG-TS goes to the segment's temporary file a megabyte at a
  time. The decoder's device is destroyed only after the encoding thread
  has ended.

- **Whole files** (`--format mp4|mkv`, OUT a file rather than a folder, no `--starts`): the same
  pipeline, a new segment (and IDR picture) at the first picture 6 s or more after the last
  one's first, as Melete forces keyframes, counted from the pictures themselves: a long still
  picture leaves no segment empty, and whatever the file says of its length (or doesn't) makes
  no difference. An MP4 source's edit list does (Decided 2026-12-29): one file shows only the
  first edit that shows media, as `pieria-audio` decodes only that and ffmpeg does both, because
  a clip cut without encoding holds pictures back to the keyframe before the cut, and they were
  shown again without sound. Sound copied beside it ends with the edit too, and keeps what comes
  before it for the output's own edit list to skip. Segments don't take the edit's end: their
  starts are the host's. MP4, Melete's offline copies, is one file with its movie box before the
  samples, as ffmpeg's `+faststart` writes it (`pieria-fmp4`'s whole-file writer): the
  samples go to a file beside OUT as they're encoded, a chunk of video and one of audio per
  part; at the end the movie box is worked out until its size settles (offsets moving to 64
  bits grow it), the samples move up in their own file to make room for it, and that file takes
  OUT's place, so the samples are on disk once, not twice. The audio's edit list always skips
  the encoder's priming, and whatever comes before the first picture; sound that starts after
  the picture waits behind an empty edit. Matroska, Melete's make-room compression, is from
  Matroska sources only: the video track described anew (codec, record, size) and every audio
  and subtitle track, attachment, chapter and tag copied, as ffmpeg's `-map 0:v:N -map 0:a?
  -map 0:s? -map 0:t? -c copy` keeps them; the encoded pictures wait in a file beside OUT, and
  OUT is written at the end through `pieria-mkv`'s writer with the copied frames as the source
  stores them and the pictures put among them by time, so the encoded video is on disk twice
  until the end. Both are written under a temporary name and renamed into place; a run that
  stops removes its temporary files.
- **Memory:** one encoder call takes at most 20 s of pictures, and each call's output is written
  as it comes (a long HLS segment in parts to its temporary file), so what's held stays bounded
  however long a segment or file runs.

Refused with status 4, so the host falls back to ffmpeg: files other than Matroska, MP4,
transport streams, program streams, AVI and ASF, video other than H.264, H.265 and MPEG-2 in transport streams, and
other than H.264, H.265 and MPEG-4 Part 2 in AVI, video other than MPEG-1 and MPEG-2 in program streams,
MPEG-1 or MPEG-2 in MP4 or AVI or in other than 4:2:0, video other than H.264, H.265, AV1, VP8, VP9, MPEG-1, MPEG-2, MPEG-4 Part 2 and VC-1 (VC-1 with `--api vaapi` or `nvdec`, or its
Advanced profile under `auto` where NVDEC is, as `gpu-vc1-decode.md` says), processing where
neither a Vulkan device nor NVDEC decodes the stream, nor the processor for its own encoder or under
`auto` (for MPEG-2, MPEG-4 Part 2, VP8 and 10-bit H.264, where the encoder's GPU isn't a Vulkan device; another size or
bit depth of other H.264 and of H.265 only needs VA-API to do both),
encoder settings no encoder here takes, audio its codec can't carry, FLAC or ALAC in MPEG-TS,
copied audio the output's container can't carry or from a transport or program stream, Matroska output from
other than Matroska, and
tracks compressed in a way the Matroska reader doesn't undo. Decided 2026-12-29: a file whose display matrix turns or mirrors its pictures has them made upright
(`picture-turning.md`), on every route by the processor and in host memory; angles between quarter
turns are status 4. Not done yet: turning pictures on the GPU, Melete's levelled
audio mode (one-pass loudness), progress lines while a whole file is made, seeking within audio that becomes AAC (a run from a later segment decodes it from the
stream's start), the HDR mastering display and light level in the outputs' containers and in the streams of GPUs' encoders, NVENC's AV1, and AV1
in MPEG-TS (refused, status 2).

Why: Melete's transcode is the largest ffmpeg job left, and every part of it already exists in
Pieria, checked on its own against ffmpeg; joining them gives the job without new codec code.
Segments made a closed group of pictures at a time match how Pieria's encoders already work
(`docs/decisions/gpu-encode-segments.md`) and let a run start at any segment with the same output.
Keeping the encoder behind one interface lets NVIDIA's HEVC and AV1 encoders, being built
separately, plug in without touching the command. Most pictures cross
through host memory because the decoders and encoders each own their device and memory. VA-API's
two share a display instead: that is the path of the GPUs least able to spare the copies, and
copying was what was left of the gap to ffmpeg there
(`docs/benchmarks/2026-12-25-transcode-surfaces.md`).

Date: 2026-12-12
