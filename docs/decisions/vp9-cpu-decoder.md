Decision: Pieria decodes VP9 on the processor in its own crate, `pieria-vp9`, written from the VP9
Bitstream & Decoding Process Specification v0.7 (the WebM project's draft of 2017-02-22), with
no other decoder's or encoder's code read, so servers with no usable GPU can make previews of
VP9 files and transcode them. It reuses `pieria-headers` for superframes, the uncompressed
header and the reference slots (`gpu-vp9-decode.md`). It was built to be right on one thread in
safe Rust first; its inner loops were then made quicker, and its frames are reconstructed on
worker threads. It isn't yet as fast as ffmpeg's decoder, so the command line's jobs don't take
it yet (`docs/benchmarks/2026-12-28-vp9-cpu-speed.md`).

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
- **Two steps a frame.** A frame's symbols are read whole first, into a grid of what each 8x8
  block is and a tape of its coefficients for each tile column; then its rows of superblocks
  are predicted, reconstructed and filtered. The next frame's symbols depend on this frame's
  (the adapted probabilities, the motion vectors and the segmentation map), not on its
  samples, so the first step of the next frame can run while the second of this one does.
- **Threads** (`threads.md`): the calling thread reads the stream; `decode_threaded` gives a
  decoder whose frames are reconstructed on worker threads, several at once, with the same
  frames in the same order. A frame's samples are handed to a shared picture a row of
  superblocks at a time, each set once when it is final, which is after the filter of the row
  below has run over its last lines. The filter runs over a row as soon as the row is
  reconstructed, and the row's last line is kept aside as it was, for the row below to be
  predicted from. A frame predicted
  from it waits only for the rows its blocks read. The tile columns of a frame are read on a
  thread each, as nothing a tile reads lies in another column. The threads use no `unsafe`:
  a row that is final is copied out of the two rows a worker holds.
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
  the `simd` module alone. The `vp9_cpu` fuzz target checks that nothing panics or hangs, that every frame is
  a whole picture of its size, and that decoding the same bytes twice, and on worker threads,
  gives the same frames; the `vp9_twins` target runs the loop filter, the transforms and the
  interpolation filters in registers, in arrays and as the specification words them, and
  checks they agree.
- **Vector code** (`simd.md`): the loop filter, the inverse transforms at 8 bits a sample and
  the interpolation filters at 8 bits are each written once over a trait of lanes of 16 bits,
  which NEON registers, SSE4.1 registers and plain arrays implement; the arrays are the twins.
  A lane type holds the value that only asking the processor makes, and each kernel runs
  inside one function compiled for the instructions. Sixteen bits are enough at 8 bits a
  sample: the transforms' numbers fit them by 8.7.1.1, their products with cosines are widened
  and rounded back, and the interpolation sums fit once 128 is taken off each sample. Samples
  above 8 bits take the transforms in 64 bits and the filters in rows the compiler
  vectorizes; their loop filter runs on the same lanes. Each kernel is kept because it
  measured faster on both architectures (`docs/benchmarks/2026-12-28-vp9-cpu-speed.md`).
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
decoded at once when the probabilities adapt, which most streams' do. Sharing rows that are set
once keeps the threads in safe Rust at the cost of one copy of each row; whether a shared plane
written in place (`h264-shared-planes.md`) is worth its `unsafe` here is for a measurement to
say. Keeping a frame whose tile overruns follows the
specification's own decoder and the reference pictures; dropping it would lose 104 of the 108
frames of the test vector that does it.

Date: 2026-12-28
