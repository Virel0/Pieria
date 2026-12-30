Decision: Pieria decodes H.264 on the processor in its own crate, `pieria-h264`, written from
ITU-T H.264's free 2024 edition, with no other decoder's code read, so servers with no usable GPU
can transcode. It reuses `pieria-headers` for everything before the slice data: parameter sets,
slice headers, picture order counts, the decoded picture buffer and the reference lists
(`h264-headers.md`, `h264-dpb.md`).

- **Scope of this first part:** the Constrained Baseline, Baseline, Main and High profiles in
  progressive frames at 4:2:0 and 8 bits: CAVLC and CABAC, intra 4x4, 8x8 and 16x16 prediction,
  inter prediction at quarter samples (luma) and eighth samples (chroma) from up to 16
  references, B pictures with spatial and temporal direct prediction, explicit and implicit
  weighted prediction, the 8x8 transform and scaling matrices, I_PCM, constrained intra
  prediction, several slices a picture in any order, and the deblocking filter.
- **Field pictures (PAFF)** are decoded too (decided 2026-12-14), alone or among frames, in a
  sequence with or without MBAFF: each field a picture of half the frame's height, kept beside
  the other field of its frame in one frame store, and read by later pictures as a field (every
  other line of a frame, or a field decoded as one) or as a frame (two fields woven), with
  field reference lists and marking from `pieria-headers`, fields' order counts, the chroma
  vector offsets between fields of opposite parity (table 8-10), direct prediction between
  frames and fields both ways (tables 8-6 to 8-8), implicit weights from fields' order counts,
  field scans, CABAC's contexts of field macroblocks, and the deblocking filter's strengths
  for fields (bS 3 across horizontal macroblock edges by intra macroblocks, and vertical vectors
  differing by 2 quarter field samples). A frame's two fields are handed on woven into one
  frame, as the GPU decoders and ffmpeg's decoder hand them on, at the frame's order count, and
  a field whose other field never comes isn't handed on, as ffmpeg's decoder doesn't hand one
  on: no frame is made up for it.
- **Unpaired fields are dropped** (decided 2026-12-14). H.264 hands a non-paired field on like
  any picture: the bumping process (C.4.5.3) outputs "a single picture", and a field is one.
  Pieria's decoder decodes such a field, keeps it for reference as H.264 says, and doesn't hand
  it on, because ffmpeg's decoder doesn't, and checking every frame against ffmpeg is how this
  decoder is tested; a frame made of one field would also need its missing lines made up, which
  H.264 leaves to the display. The frames after it keep their own times where times come from
  the container: in Matroska and MP4 each frame carries the tag of its access unit, so a
  dropped field leaves a gap rather than shifting later frames. A raw elementary stream has no
  such times: where the CLI times its pictures by the stream's frame rate, the frames after a
  dropped field come one frame period early.
  Checked bit for bit against ffmpeg, on 1 and 4 threads, with the same frames left out: the
  committed unpaired-field stream, and locally unpaired fields part way through a group of
  pictures, just before an IDR picture and at the end of a stream.
- **MBAFF frames** are decoded too (decided 2026-12-14): macroblocks in pairs, each pair two
  frame macroblocks or two field macroblocks, with the pair's flag read or inferred (7.4.4)
  and a skipped top macroblock decoded once its pair's flag is known; neighbours found by
  table 6-4, whose locations for the block above and left of a block are its bottom right
  sample, not its top left one; vectors and reference indices scaled between frame and field
  neighbours (8-217 to 8-220) and CABAC's vector differences and reference contexts likewise
  (9-12, 9-15, 9-16); field macroblocks predicting from fields (8.4.2.1) with their weights
  and order counts; direct prediction from MBAFF frames (table 8-8's AFRM rows); and the
  deblocking filter's mixed edges, a left edge taken line by line and the top of a frame pair
  under a field pair filtered once for each field (8.7.1). The picture's grids hold each pair's
  top macroblock above its bottom one, field pairs too, and the deblocking filter and the
  rows handed to other threads go by pairs of rows. A pair a damaged slice decoded half of
  is concealed in its kind, so the macroblock concealed takes the lines the decoded one left.
  A slice's decoding is generic over the picture's layout (`Raster` for frames and fields,
  `Pairs` for MBAFF frames), so the neighbour lookups a frame's macroblocks make hold no MBAFF
  code: with a run-time test in them, progressive 1080p High decoded 2.7 % slower than before
  MBAFF, which the speed rule doesn't allow. Two copies of the reconstruction left intra
  prediction out of line, so it is marked to be inlined.
- **9 and 10 bits a sample** are decoded too (decided 2026-12-24): the High 10 and High 10 Intra
  profiles (110), and 4:2:0 pictures of a High 4:2:2 stream (122), which A.2.6 allows and are
  High 10's, with everything above: both entropy coders, frames, MBAFF frames and field
  pictures, the 8x8 transform, scaling matrices, weighted prediction, I_PCM. No GPU interface
  Pieria drives decodes the format. What the depth changes is what the specification says it
  does: QPs go down to `-QpBdOffset` (7.4.3) and `mb_qp_delta` further each way (7.4.5), the
  transform scales with `QP'` (8.5.8), the chroma QP table applies above 0 only, explicit
  weighting's offsets (8.4.2.3) and the deblocking filter's α, β and tC0 (8.7.2) are multiplied
  by `1 << (BitDepth - 8)`, I_PCM samples have the stream's depth, and clipping is to it.
  - *The depth is a type.* The decoder is generic over its sample, `u8` or a two-byte number of
    9 or of 10 bits (`sample.rs`), and compiled once for each, so the depth is a constant
    everywhere and the code for 8 bits is what it was: no test of the depth, no wider sample.
    A run-time depth, or 16-bit samples for all, would have cost every 8-bit stream time and
    memory, which the speed rule doesn't allow. The price is a larger binary.
  - *Refused:* luma and chroma of different depths, which the syntax allows
    (`bit_depth_chroma_minus8`): no encoder at hand writes them and no output format Pieria has
    holds them; more than 10 bits, which only the 4:4:4 profiles allow; and
    `qpprime_y_zero_transform_bypass_flag` (lossless macroblocks), which High 10 doesn't allow
    (A.2.5), so a stream saying both is not one.
  - *Vector code* (`simd/deep`): the transforms, the interpolation filters, weighted prediction
    and the deblocking filter, in 16-bit lanes, written once over the few instructions that
    NEON's file and SSE2's name alike, each with a twin: the plain-Rust code of 8 bits compiled
    for these samples. The means of two predictions have none, as the compiler's
    own vectors are faster on x86-64 (`docs/benchmarks/2026-12-24-h264-cpu-ten-bits.md`).
- **Refused as unsupported** (`Error::Unsupported`, exit status 4 from `pieria decode`), as the
  first picture needing them begins: 4:2:2, 4:4:4 and monochrome, the 4:4:4 profiles, Extended,
  more than 10 bits, luma and chroma of different depths, lossless macroblocks, slice groups,
  data partitioning, SP and SI slices.
- **Output** matches the GPU decoders' ([`pieria_gpu::decode::Frame`]): each frame cropped, as
  NV12, or P010 above 8 bits (each sample in the top bits of two bytes, at 9 bits too), in
  output order through the decoded picture buffer's bumping (C.4), with its picture order
  count and the tag of the unit its first slice came in (`Decoder::set_tag`), so
  `transcode`, `trickplay` and `black-frames` can take it as their CPU fallback.
- **Damage:** slice data that breaks a rule stops its slice, as does a slice reaching a
  macroblock an earlier slice of the picture decoded (its row may already be filtered and read
  by other pictures); every macroblock no slice decoded is concealed, left out
  of the deblocking filter, and counted. In a P or B picture it is predicted whole from one
  motion (decided 2026-12-29): of those of the macroblocks around it, those the last reference
  picture had in the same place, and none, the one that leads to where the two lines or columns
  just outside the macroblock look most like this picture's, the boundary matching of published
  work on concealment. Only decoded macroblocks are compared with, as one concealed from the same
  motion would always fit. In an I picture and an MBAFF frame it is copied
  from the same place in the last reference picture (mid-grey without one). Copying everywhere,
  as before, left an error that lasted until the next IDR picture wherever anything moved: over
  269 slices cut short in the tests' streams, one at a time, the squared error is half of what
  copying left (geometric mean), less in 203 of them and at worst 2.7 times as much. A list entry H.264 calls "no reference picture" (a
  stream starting mid-way, a lost picture) predicts from the last reference picture decoded
  (mid-grey before there is one), and frames inferred for a gap in `frame_num` are filled from
  it, as the GPU path fills them. After memory management operation 5, a picture is kept with
  its counts less its own (`tempPicOrderCnt`, 8.2.1), as later pictures' temporal direct
  prediction and implicit weights see it. Redundant slices are passed over.
- **Hostile input:** every picture's planes and grids are allocations within `Limits`, and
  all of the decoder's pictures together (the buffer's frames, the picture being decoded and a
  grey stand-in, the decoding picture's grids and the frame handed on) stay within 16 of the
  largest allocations the limits allow: past that, the
  buffer is held to the frames the level allows (a level table A-1 lacks counts as its
  largest), and a stream that doesn't fit even so is refused (`Error::TooLarge`). Every loop
  is bounded by the picture's macroblocks or a fixed count; Exp-Golomb codes past 31 zeros,
  levels past 16 bits and the like are refused or clamped where a conformant stream can't
  reach them, so nothing overflows. A macroblock that reads past its slice's data is concealed
  with the rest. No `unsafe` outside the `simd` module (below). The `h264_cpu` fuzz target
  checks that nothing panics or hangs and that every frame is a whole picture, NV12 at 8 bits
  and P010 above; `h264_deep` does so for any depth, and that one thread and three give the same
  frames.
- **Tables:** the CAVLC code tables, CABAC's range and transition tables, context
  initialisation values, scans, quantisation and deblocking tables were written from the
  specification's tables. The tests check what can be checked without the text: each VLC table
  is a prefix code whose Kraft sum leaves only the codes H.264 leaves unused, the scans and
  coded block pattern maps are permutations, and every stream decodes bit for bit as ffmpeg's
  decoder does. Two entries were wrong when first written and found that way: `coeff_token`'s
  codes for 3 trailing ones with 11 and 12 coefficients (0 ≤ nC < 2) were swapped, and its code
  for 3 trailing ones with 4 coefficients (2 ≤ nC < 4) is `0100`. The third bin of a B slice's
  `mb_type` (CABAC) takes ctxIdx 32 after a second bin of 0 and 31 after a 1: the other way round,
  every x264 B slice desynchronises at its first macroblock. Two ranges of context values were
  wrong too, `cabac_init_idc` 1's ctxIdx 417 to 435 and 2's 227 to 275, and were refused until
  checked against the 08/2024 edition's text (decided 2026-12-13): a script extracted tables
  9-12 to 9-24 from it, every other value matched, and the tests check those two ranges entry
  by entry.

Why: Melete transcodes on whatever server it runs on, and many have no GPU that decodes H.264, or
none at all (decided 2026-12-12). Reusing the headers and the buffer the GPU path already trusts
keeps one reading of H.264's high-level syntax. Refusing what isn't decoded bit for bit yet is
better than handing on wrong pictures: Melete can fall back to ffmpeg for those files.

Checked against ffmpeg 9.0's decoder used as a black box, frame by frame (CRC-32 of each NV12
picture, or the raw planes compared byte for byte): 7 streams of this crate's own made by x264
(`tests/files/make.sh`), 5 of the GPU decoders' test streams (High with a B-pyramid, CAVLC with
slices, scaling matrices, Constrained Baseline cropped to 174 × 142) and the gap stream up to
its gap; 37 more x264 streams covering both entropy coders, QPs 1 and 51, temporal and spatial
direct prediction, weighted prediction, 16 references, every partition size, constrained intra
prediction, four slices a picture, deblocking offsets, every `cabac_init_idc` with and without
the 8x8 transform, and fake-interlaced coding, and three streams of a hardware encoder
(Baseline, Main and High); and 240 frames each of 1080p High and 720p Main CAVLC with noise
added: every one bit for bit. Not exercised by any stream at hand: explicit weights in B slices
(`weighted_bipred_idc` 1), I_PCM, `direct_8x8_inference_flag` 0 and long-term references; ITU-T
H.264.1's conformance bitstreams would cover them, but their download carries no licence for use
in tests, so they are neither committed nor fetched.

Field pictures were checked the same way. No encoder at hand writes them, so the `fields`
example crafts them from x264's encodes (`tests/files/make.sh`): CAVLC encodes of a source's top
and bottom fields at half height become field pairs, with slice headers written anew and every
reference list spelled out, among frames from a full-height encode. Three such streams are
committed (fields only with 8x8 transforms and scaling matrices; fields and CABAC frames by
turns with temporal direct prediction both ways, explicit and implicit weights and two slices a
picture; and an unpaired field), and 16 more were compared locally (spatial and temporal direct,
fields only and three patterns of fields and frames, fields predicting from their own frame's
other field, and unpaired fields part way through a group of pictures, before an IDR picture and
at the end), on 1 and 4 threads: every frame bit for bit, and both decoders leave out the same
frames. CABAC field pictures were not exercised: the crafting copies slice data, and CABAC's
data read in a field takes the field contexts, which MBAFF's field macroblocks exercise instead.

MBAFF frames were checked the same way: three committed streams (x264's CABAC and CAVLC, and
MBAFF frames by turns with field pairs), the four MBAFF streams already in the repository (the
GPU decoders' and `pieria-headers'`), and 44 more made locally: I, P and B pictures in both
entropy coders with the deblocking filter off and on, temporal and spatial direct prediction
with B-pyramids and up to four references, every partition size, explicit and implicit
weights, three and four slices a picture, `cabac_init_idc` 1 and 2, scaling matrices,
constrained intra prediction, bottom field first, 176x144 cropped, a 64x384 picture
scrolling, and MBAFF frames mixed with field pairs three ways; on 1 and 3 threads: every frame
bit for bit. One made with x264's constrained intra prediction and bottom field first was left
out: ffmpeg's decoder reports an error in it where a frame macroblock's left samples come from
a field pair of an intra and an inter macroblock.

9 and 10 bits were checked the same way, on 1, 4 and 16 threads, against ffmpeg's decoder: ten
committed streams (`tests/files/deep/make.sh`; x264 writes 10 bits, and the `nine` example rewrites
its parameter sets for 9, whose slice data then says other pictures, the same in both
decoders), and about 240 made locally by x264 over both entropy coders, QPs from below 0 to 51,
MBAFF, crafted field pictures, scaling matrices, weights, sizes and slices a picture at random.
Every frame is the same but in MBAFF streams with constrained intra prediction, as noted above:
ffmpeg's decoder reports an error in some of them, at 8 bits as at 10, and x264's own
reconstruction of them is neither decoder's, which is still to be looked into. QPs of
neighbouring macroblocks more than 26 apart are what found a mistake: CABAC's `mb_qp_delta`
stopped at the codes 8 bits allow.

Speed, on one thread (`docs/benchmarks/2026-12-13-h264-cpu-decode.md`): 3.0 times ffmpeg's
single-threaded decode on 1080p High and 4.8 times on 720p Main CAVLC, with about 60 % of its
peak memory; a sample spends about a quarter of the time each in the deblocking filter, in CABAC
and in interpolation. The plan, in steps:

- **Plain Rust** (done, `docs/benchmarks/2026-12-13-h264-cpu-plain-rust.md`: 1.8 to 2.4 times
  ffmpeg's single-threaded time on aarch64, 2.9 to 3.6 on x86-64): CABAC's registers held in
  locals through a block's bins, with `codIOffset` at a fixed bit and the data read a word
  ahead, and each bin's outcome chosen by masks; the deblocking filter's strengths worked out
  once per edge, edges of strength 0 skipped, horizontal edges filtered as lanes the compiler
  vectorizes and vertical edges a row at a time; interpolation from a window of the reference,
  by rows; residual levels read straight into their raster places. No macroblock allocates.
- **Fewer copies in motion compensation** (decided 2026-12-14,
  `docs/benchmarks/2026-12-14-h264-cpu-mc.md`): on a clean source (`testsrc2` with no noise
  added), writing predictions into the picture and copying reference samples took a third of
  the time, more than CABAC's residual blocks. Each block's predictions are now written by its
  width, rows whose size the compiler knows, with the case (one list or two, weighted or not)
  chosen once per block rather than per row; weights
  of `1 << logWD` with no offsets, as implicit weights are midway between two references, are
  written as no weighting, which they equal exactly (a unit test checks every pair of samples
  for every `logWD`). A block whose vector has no fraction and that lies inside its reference
  copies its rows from the reference's lines, with no window of samples between. Taking each
  published row of a reference once for a window, on threads, rather than each line through
  `Frame::luma`, was tried too and gained nothing; it was left out.
- **Threads** (done, `threads.md`, `docs/benchmarks/2026-12-13-h264-cpu-threads.md`):
  `decode_threaded` decodes pictures on worker threads in a wavefront, each waiting only for
  the rows of its references its vectors reach; `pieria decode --threads N` takes it, and
  without the flag one more than the processors offered, at most 16, as ffmpeg's decoder takes
  (decided 2026-12-16, `threads.md`): a worker waits for its references' rows, and on 4 cores
  5 workers decoded 1080p High 5 % and 1080i MBAFF 7 % faster than 4. Every thread count gives the
  same frames and stats, damaged streams' included: on one thread too, the deblocking filter
  runs a row behind the decoding (a row is filtered once the row below it is decoded, as intra
  prediction reads unfiltered samples), and a picture is published row by row on threads or
  moved in whole on one thread. A reference picture keeps, for later pictures' direct
  prediction, only its macroblocks' corner vectors where `direct_8x8_inference_flag` is set,
  and a picture no other refers to keeps none. Each worker holds one picture's grids, and no
  planes of its own: it decodes into the picture's, where other workers read each row once it
  is published (decided 2026-12-26, `h264-shared-planes.md`; before, in a window of rows that
  were then copied out). Each picture decoding or waiting to be
  handed on holds its own planes, so threads add about two pictures each to the memory the
  budget above counts. A picture's slices are not
  decoded in parallel: the pictures around it already keep every thread busy, and a slice apart
  would need grids of its own, adding memory the speed rule counts.
- **Vector code** (`simd.md`, `docs/benchmarks/2026-12-13-h264-cpu-simd.md`): the crate's
  `simd` module, `unsafe` allowed there alone, with NEON on aarch64 and SSE2 on x86-64, each
  checked for at run time. It turns a vertical edge's 16 rows of 8 samples into 8 lanes of 16
  and back, so the deblocking filter filters vertical edges in the same vectorized lanes as
  horizontal ones, and does the 4x4 inverse transform and its addition in 32-bit lanes. Each
  has a plain-Rust twin, which the tests and the `h264_simd` fuzz target compare it with, bit
  for bit. The 8x8 inverse transform and interpolation stay in plain Rust, which the compiler
  vectorizes; vector code for them waits for a benchmark showing a gain. (The 8x8 transform
  has it now, below. Interpolation was tried on 2026-12-14: NEON and SSE2 from the block's
  window of reference samples matched the twin but took 1 % less time on aarch64 and up to 2 %
  more on x86-64, as copying the window, not the arithmetic, is most of its cost; it was left
  out then, and has it now with the window left out where it isn't needed, below.)
- **The 8x8 inverse transform in vector code** (decided 2026-12-14,
  `docs/benchmarks/2026-12-14-h264-cpu-idct8.md`): its column pass gathered each column and
  ran in scalar code, 4 to 6 % of a High stream's time. It now runs in 32-bit lanes as the 4x4
  transform does, a row's eight values in two vectors, the block's 4x4 quarters transposed
  before the row pass and back before the column pass, so each pass works on eight vectors
  whose lanes are rows, then columns; the sums are the twin's (`transform::idct8_block`), and
  the narrowing saturates as clipping does. The tests and the `h264_simd` fuzz target compare
  the two bit for bit.
- **The deblocking filter's arithmetic in vector code** (decided 2026-12-14,
  `docs/benchmarks/2026-12-14-h264-cpu-deblock.md`): a profile of the vector-code step still
  put the deblocking filter at a sixth to a third of the time, as `i16` lanes with every
  outcome worked out on every line. Each edge is now 16 lanes of bytes in NEON or SSE2
  registers, a luma edge's 16 lines or a chroma edge's 8 lines of Cb and of Cr together:
  `filterSamplesFlag`, `ap` and `aq` are byte comparisons of absolute differences, an edge
  none of whose lines passes is left before any sum, and the normal and strong filters are
  separate paths, as an edge's bS is 4 on all its lines or on none. The sums that can leave 0
  to 255 are worked in 16-bit halves and narrowed with saturation, which clips where the twin
  clips and changes nothing where the result is a sample. The twin is the scalar filter as
  before, run on each half of 8 lines; the tests and the `h264_simd` fuzz target compare them
  bit for bit. An MBAFF macroblock's left edge beside a pair of its own kind (frame beside
  frame, field beside field) has one macroblock across every line, at the same lines, so it is
  filtered whole like a frame's; only edges beside a pair of the other kind still go a line at
  a time. 10 to 15 % less time on one thread on aarch64 and 13 to 18 % on x86-64.
- **MBAFF neighbour lookups** (decided 2026-12-14,
  `docs/benchmarks/2026-12-14-h264-cpu-mbaff-neighbours.md`): 1080i MBAFF spent about a tenth
  of its time finding neighbours by table 6-4, 38.3 million lookups for 120 frames. A third were
  intra prediction asking, line by line, whether the samples left of a block were there; without
  constrained intra prediction those lines all lie in the pair to the left, so one lookup
  answers for them. Most of the rest asked for the same few places outside the macroblock (left
  of each row of blocks, above, above right, above left, `mbAddrA` and `mbAddrB`), so each answer
  is kept while the macroblock is decoded and set aside when a pair's kind is set or a picture
  starts; 10.6 million lookups were left. MBAFF frames decode 3 % faster on one thread on
  aarch64 and 6 % on x86-64. Working out every neighbour of a pair when its kind is set took more
  instructions than it saved and was left out.
- **Interpolation in vector code, from the reference's lines** (decided 2026-12-16,
  `docs/benchmarks/2026-12-16-h264-cpu-pass3.md`): a block whose reference samples, with the
  6-tap filter's reach (two samples before, three after) or the chroma filter's, lie inside a
  reference held whole is filtered straight from that reference's lines; only a block reaching
  past the picture's edge, or one predicting from a picture still being decoded on another
  thread, is copied into a window first. The filters then run in NEON and SSE2: the 6-tap sums
  in 16-bit lanes, 8 samples a vector, narrowed by a rounding, saturating shift (the twin's
  `(sum + 16) >> 5` clipped); the centre samples' second pass in 32-bit lanes; the means of two
  predictions as rounding halving adds; chroma's weighted sums in 16-bit lanes. A vector load
  near the end of a plane takes the bytes there and zeros past them. The plain-Rust filters are
  the twins; the tests and the `h264_simd` fuzz target compare them bit for bit at every block
  size, from whole windows and from windows cut short after the last sample a block needs.
- **Films by small steps, counted in instructions** (decided 2026-12-26,
  `docs/benchmarks/2026-12-26-h264-cpu-small-steps.md`): on films no part of the decoder stands
  out, so a rule that asks each change for 3 % keeps none. An exact change is kept where it
  lowers x86-64's instructions, which repeat to the last digits, on the mean of two films and
  makes neither slower; cycles, which move by some per cent with where the code lies, are
  compared over four layouts at the end. Twenty-six such changes are kept together. What they
  have in common: a macroblock's neighbours, references, QPs and thresholds are looked up once
  and passed by reference; its motion, modes and counts are written as rows, and left alone where
  they are what they would become; how its motion is split is noted when it is read, so neither
  prediction nor the deblocking filter searches for it; and the x86-64 filters are compiled for
  each block size, their rows checked once through a window (`simd/x86/rows.rs`), with the
  plain-Rust filters as twins as before.
- **Macroblocks read ahead of their reconstruction** (decided 2026-12-29,
  `docs/benchmarks/2026-12-29-h264-cpu-batches.md`): a slice in raster order reads up to 32
  macroblocks, keeping each one's type, `QPY` and coefficients, then reconstructs them in the
  order they were read (`slice/batch.rs`). The code that reads the syntax and the code that
  predicts and transforms are each larger than a small processor's instruction cache, and one
  macroblock at a time fetched both again for every macroblock: on a four-core x86-64 machine the
  front end lost a tenth of the processor's slots to instruction cache misses, 2.5 times ffmpeg's.
  Nothing the syntax needs comes from samples, and what reconstruction needs of a macroblock is in
  the picture's grids but its `QPY` and coefficients. A batch ends with its row and with its
  slice, and each macroblock is counted as decoded once its samples are there, so rows are
  filtered and published at the same points and every thread count still gives the same frames. A
  macroblock that read past its slice's data is reconstructed, then taken back, as before. MBAFF
  frames are decoded pair by pair, as they were: batching them would have to keep each
  macroblock's parity too, and wasn't tried. The price is 32 macroblocks' coefficients for each
  thread, about 83 KiB, and about 1 % more instructions. A sink that only writes its frames has
  `Frame::write_packed`, which writes NV12 or P010 from the picture as `write_planar` writes three
  planes; `pieria gpu-decode` takes it, as copying each finished picture for it cost a tenth of
  the cycles of decoding on that machine.
- **SSSE3 for the 8-bit prediction filters, and less code** (decided 2026-12-29,
  `docs/benchmarks/2026-12-29-h264-cpu-kernels.md`): on x86-64 the luma filters and chroma's
  bilinear one need SSSE3, whose multiply-and-add of byte pairs halves their time. Two earlier
  trials had found no gain and left it out. The SSE2 filters went, rather than keep a third set
  beside the twins: a processor without SSSE3 runs the twins. A block with one reference and no
  weights is filtered straight to its place in the picture. The filters are compiled for each
  width, no longer for each size, and rows a plane's end cuts short are copied before the same
  filter: with the decoder's busy code three times the instruction cache of a small processor, a
  copy of a filter less is worth more than what it saved. A block of the 8x8 transform whose
  levels add up to at most 14,000 is worked in 16 bits, where no sum can pass them; the bound is
  worked out beside the code and tested on both sides. The arithmetic decoder looks up how far
  its range moves up on x86-64. A step's cycles are compared over four orders of the functions,
  as where the linker puts them alone moves the cycles by 1 %.

Date: 2026-12-26
