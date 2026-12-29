Decision: Pieria decodes VP9 on the processor in its own crate, `pieria-vp9`, written from the VP9
Bitstream & Decoding Process Specification v0.7 (the WebM project's draft of 2017-02-22), with
no other decoder's or encoder's code read, so servers with no usable GPU can make previews of
VP9 files and transcode them. It reuses `pieria-headers` for superframes, the uncompressed
header and the reference slots (`gpu-vp9-decode.md`). It was built to be right on one thread in
safe Rust first; its inner loops were then made quicker, and its frames are reconstructed on
worker threads. On a small x86-64 machine decoding takes 1.03 times ffmpeg's wall time at 8 bits, 1.11
at 10 and 1.4 at 12 (`docs/benchmarks/2026-12-28-vp9-cpu-ten-bits.md`, which has aarch64's too); the
command line's jobs take it where no GPU
decodes VP9 (`vp9-cpu-path.md`).

- **Scope:** profiles 0 and 2, 4:2:0 at 8, 10 and 12 bits. The compressed header with every
  change to the probabilities, the four frame contexts with each way of resetting them, and the
  probability adaptation after a frame; every block size from 4x4 to 64x64 and every partition,
  the ones a frame's edge forces among them; every intra mode; inter prediction from one frame
  or the average of two, with the candidate motion vectors of the frame's own blocks and of the
  frame before, vectors to an eighth of a sample, and the four interpolation filters, chosen by
  frame or by block; reference frames of another size; the DCT and ADST of 4 to 32 samples
  and the Walsh-Hadamard transform of lossless frames; segments with each feature, their map
  coded, predicted from the map before, or kept; tiles in columns and rows; intra-only frames,
  error resilient frames, frames never shown and frames shown again (`show_existing_frame`);
  and the loop filter with its levels by segment, reference frame and mode.
- **Refused as unsupported** (`Error::Unsupported`), as the first frame of one comes: profiles 1
  and 3, whose chroma isn't 4:2:0. The frame isn't decoded, and the frames after it are dropped
  up to the next key frame.
- **Output** has the shape the GPU decoders hand on: each frame at its own size, as NV12 at 8
  bits and in the same layout with two bytes a sample above (P010 at 10 bits, the samples in
  the top bits), in the order the stream shows them, with the tag of the chunk that showed it
  (`Decoder::set_tag`).
- **Two steps a frame.** A frame's symbols are read first, into a grid of what each 8x8 block is
  and a tape of its coefficients other than 0 for each tile column; then its rows of superblocks are
  predicted, reconstructed and filtered. The next frame's symbols depend on this frame's
  (the adapted probabilities, the motion vectors and the segmentation map), not on its
  samples, so the first step of the next frame can run while the second of this one does.
- **Symbols a row at a time where they may be** (decided 2026-12-28). Where the probabilities
  don't adapt after a frame (`frame_parallel_decoding_mode` or an error resilient frame) and
  it has no segments, all the next frame needs of its symbols is the motion vector of the
  block in the same place. Such a frame's tiles are read on a worker (`decoder/coded.rs`): each row of
  superblocks goes to the worker reconstructing the frame as soon as it is read, and its
  motion vectors to the next frame's reader (`grid::Motion`). At most 17 rows are read ahead, and
  their buffers go round, from frame to frame too: up to 16 no frame needs are kept. One thread does the two steps of each row in turn. Every other frame is
  read whole on the calling thread before the next is begun, as it has to be. A row's
  symbols can't outgrow the limits: a frame so wide that one may is refused.
- **Threads** (`threads.md`): the calling thread reads the stream; `decode_threaded` gives a
  decoder whose frames are reconstructed on worker threads, several at once, with the same
  frames in the same order. A frame is reconstructed in place in three whole planes that the
  frames predicted from it read (decided 2026-12-28; before, a worker held two rows of
  superblocks of its own and copied each finished row out). Each plane is split once into two
  ends (`picture/shared.rs`, the module `pieria-h264` has, whose reasons are in
  `h264-shared-planes.md`): the thread decoding the frame reads and writes the rows not
  handed on, and hands rows on from the top; every other thread reads only rows handed on.
  The rule for when: a row of superblocks is handed on once it is filtered, bar its last
  eight rows of samples, which the filter of the row below may read and change; they go with
  that row, and the last row of superblocks goes whole. The filter runs over a row as soon as
  the row is reconstructed, and the row's last line is kept aside as it was, for the row
  below to be predicted from. A frame predicted from it waits only for the rows its blocks
  read. A frame that stops short hands on what is left as zeros. Planes come from a pool the
  decoder keeps and go back to it with the frame, as they were: a frame writes every sample
  that is read later, since prediction reads a reference only up to its last sample. The
  tile columns of a frame are read on a thread each, all at once, as nothing a tile reads
  lies in another column. That module is the threads' one `unsafe`; its tests and the
  picture's run under Miri.
- **Where streams start, and damage:** decoding starts at a key frame or, as 8.2 allows, at an
  intra-only frame, with the frame contexts as a reset leaves them; frames before are passed
  over and counted. A frame whose headers can't be read is dropped with every frame after it
  up to the next key frame, as `gpu-vp9-decode.md` says and for its reason: what it would have
  left for the frames after it can't be known. A tile whose symbols run past its data is
  different: the specification's decoder reads zeros there (9.2.2), libvpx does the same, and
  the official test vectors hold such a stream whose pictures follow from it, so the frame is
  kept and the tile counted (`Stats::overrun_tiles`).
- **Hostile input:** a frame's planes, grid and tapes are allocations within `Limits`; every
  loop is bounded by the frame's blocks; coefficients and motion vectors past what a
  conformant stream holds wrap or are clamped, so nothing overflows; `unsafe` is allowed in
  the `simd` module and in `picture/shared.rs` alone. The `vp9_cpu` fuzz target checks that nothing panics or hangs, that every frame is
  a whole picture of its size, and that decoding the same bytes twice, and on worker threads,
  gives the same frames; the `vp9_twins` target runs the loop filter, the transforms and the
  interpolation filters in registers, in arrays and as the specification words them, and the
  rows of a frame handed on both ways they are written, and checks they agree.
- **Vector code** (`simd.md`): the inverse transforms and the loop filter
  above 8 bits a sample are each written once over a trait of lanes of 16 bits, which NEON registers, SSE4.1
  registers and plain arrays implement; the arrays are the twins. A lane type holds the value
  that only asking the processor makes, and each kernel runs inside one function compiled for
  the instructions. Sixteen bits are enough at 8 bits a sample: the transforms' numbers fit them
  by 8.7.1.1, and their products with cosines are widened and rounded back. Above 8 bits they are for
  a block whose coefficients, signs dropped, add up to less than 30,000, as no number of a transform
  passes that sum but by the rounding; below 130,000 a block takes 32 bits and past that 64, a number
  at a time (`transform/reach.rs`, whose test works the bound out; decided 2026-12-28). A transform goes
  from the coefficients to the plane without leaving the registers: rows are turned into columns
  within them, and the result is added to the samples where they lie. The loop filter is
  compiled apart for each filter size, so the lanes of an edge stay in registers. At 8 bits it
  works in bytes, over a trait of its own (`simd/bytes.rs`): sixteen places along an edge at
  once, eight each of two blocks whose levels and sizes may differ, with only the sums of the
  wide filters in 16 bits. The rows it reads and writes are checked once for a whole edge
  (`simd/window.rs`). The interpolation filters at 8 bits take sixteen samples at a time in
  bytes: the walk over a block is written once (`inter/walk.rs`), finding each row of samples
  once, and each kind of register only makes the sums, in 16 bits that wrap, as the twin does a
  place at a time. Samples above 8 bits have interpolation kernels of their own (`taps/wide.rs`), with sums of 32
  bits, and their loop filter reads and writes the plane through the same windows. Each kernel is kept because
  it measured faster on both architectures (`docs/benchmarks/2026-12-28-vp9-cpu-speed.md`,
  `2026-12-28-vp9-cpu-in-place.md`, `2026-12-28-vp9-cpu-faster.md`,
  `2026-12-28-vp9-cpu-ten-bits.md`). Decided 2026-12-29
  (`docs/benchmarks/2026-12-29-vp9-cpu-low-power.md`): a pair of edges is filtered in a function
  compiled for the instructions (`Lanes::within`), as the compiler otherwise made one without
  them, each instruction a call; and x86-64 writes a frame handed on past the caches
  (`simd/stream.rs`). The kernels' tests run
  under Miri, a few rounds each, for x86-64 with SSE4.1 and for aarch64. Miri has no
  `vshlq_s16`, so the lanes shift one number at a time there, and no `vqmovn_u16` or
  `vqrshrun_n_s32`, so the interpolation's tests run for x86-64 alone.
- **Symbols.** Reading coefficients waits on the boolean decoder: each read needs the range
  the one before left. The way from range to range is kept short (one multiply-add and a
  shift for the split, a compare with the top byte of the value, the range's leading zeros
  as a byte for the shift, from a table), a run of zero coefficients is a loop of its own, and what reading a coefficient needs of its
  place (the place, those its context comes from, its band) is one entry of eight bytes in a
  table worked out for each scan at build time.
- **Tables** are copied from the specification's text by a script that stands beside them
  (`src/tables/extract.py`): the scans, the conversion tables, the default and fixed
  probabilities, the Pareto table, the filters and the quantizer steps at all three bit
  depths (`pieria-headers` holds the steps of 8 and 10 bits for the GPU decoders, and gives
  none at 12, which its callers rely on). The script checks each table's shape.
- **Checked against libvpx, ffmpeg and the official test vectors,** every frame, bit for bit
  (`docs/observations/vp9-cpu-decoder.md` has the counts). Where a tool can't be had from the
  encoder at hand, a test-only writer crafts streams that hold it (`src/craft.rs`): a test
  plans each frame's header, and the frame's symbols are chosen at random by the decoder's own
  reading code, which is written over a source of bits that is the boolean decoder in a
  decoder and a coder of chosen bits in the tests. So a crafted stream is read back the way
  it was written, and other decoders say whether it was read as the specification means.
  The tests count which coding tools their streams reach, and fail if one isn't reached.
- **Where the specification left a choice,** and what settled it: `kf_partition_probs` are the
  probabilities of intra frames (9.3.2 says the opposite in one sentence, against the rest of
  the text and every decoder); the special case of counting `more_coefs` that 9.3.4 announces
  isn't in the draft, and counting each one read gives libvpx's pictures; a symbol the tree
  selection gives without reading (the last bit of a motion vector without high precision, a
  partition forced at the frame's corner) is counted as 9.3 words it; `ref_frame_sign_bias` is
  cleared by `setup_past_independence` for an error resilient inter frame, as 7.2 says and
  libvpx does.

Why: VP9 is the codec of much of the web's video and of many files in a library, and it was the
one codec a server without a usable GPU couldn't decode with Pieria. Reading a frame's symbols
apart from reconstructing it costs a pass over a tape, and buys the one way VP9 frames can be
decoded at once when the probabilities adapt, which most streams' do. Rows set once and copied
out kept the threads in safe Rust at first; decoding in place in shared planes was allowed
if it measured as a gain on one thread and at the default threads, and it did on both
machines (6.16 s to 5.7 s and 1.38 s to 1.17 s on aarch64, 18.0 s to 16.5 s and 5.45 s to
4.94 s on x86-64, in less memory): the copies went, and so did the window every block that
crossed from one row of superblocks to the next was copied into. Keeping a frame whose tile overruns follows the
specification's own decoder and the reference pictures; dropping it would lose 104 of the 108
frames of the test vector that does it.

Date: 2026-12-28
