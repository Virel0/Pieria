Decision: Pieria encodes AV1 on the CPU with an encoder of its own, the crate `pieria-av1enc`,
written from the AV1 Bitstream & Decoding Process Specification (v1.0.0 with errata 1, the
Alliance for Open Media's text as its av1-spec repository publishes it, commit 5e04f3f) and, for
the configuration record, the AV1 Codec ISO Media File Format Binding.
- **Sources:** those specifications and the published AV1 papers only. No AV1 encoder's or
  decoder's source is read (libaom, SVT-AV1, rav1e, dav1d, rav1d, FFmpeg, GStreamer or any
  other), nor writing that quotes it. Decoders are black boxes: dav1d and ffmpeg's libdav1d
  decoder are run on the encoder's streams to check that each decodes without a message and that
  the frames decoded equal the encoder's own reconstruction bit for bit. What the specification
  leaves to an encoder (forward transforms, quantizer rounding, the choice of partitions and
  modes, how the arithmetic encoder carries and ends) is worked out here from the decoding
  process it has to invert. IVF, which no AV1 specification covers, is written in its common
  layout (a 32-byte file header, a 12-byte header per frame, little-endian) and checked by both
  decoders reading it.
- **Tables:** the default CDFs (10.3), the default scans, the quantizer lookups, the smooth
  weights, `Dr_Intra_Derivative`, `Cos128_Lookup`, `Size_Group`, `Subpel_Filters` and the
  context offset tables are copied out of the specification's text by
  `crates/pieria-av1enc/src/tables/extract.py`, which finds each table by name and checks its
  count against the dimensions; the few tables of names (`Mode_To_Txfm`, the intra and inter
  transform sets) are written out by hand from section 5.11. Each generated file names its
  source: the av1-spec repository, commit 5e04f3f, and the Alliance for Open Media's
  copyright. Decided 2026-12-13: these tables are treated as the ITU-T (H.262) and ETSI
  (AC-3, DTS) tables Pieria already holds are, as functional data every implementation must
  contain, copied number for number with their source recorded. The repository's LICENSE
  gives a copyright line and points to aomedia.org/license, which covers AOMedia's patent
  licence and its software but says nothing about copying the specification.
- **Pipeline:** a picture is extended to whole 64 × 64 superblocks by repeating its edge
  samples. Each superblock is searched, then written. The search tries each square from 32 × 32
  down to 8 × 8 whole and as four quarters, keeping the cheaper by squared error plus a Lagrange
  multiplier times an estimate of the bits; 64 × 64 squares are always split. A block's luma mode
  is the best of the four modes that predict it best by summed absolute difference, each tried
  with every transform type its size allows; its chroma mode likewise, with the transform type
  the mode implies. The tile is then written: partitions, modes and coefficients with CDFs that
  adapt as they code (8.3), then the OBUs: a temporal delimiter, the sequence header, and a frame
  OBU of the uncompressed header and the one tile.
- **Reconstruction loop:** every trial is reconstructed with the decoder's own processes: intra
  prediction with its edges, `BlockDecoded` flags and availability (7.11.2), dequantization
  (7.12.3), the inverse transforms step by step (7.13) and the clip to the bit depth. The block
  chosen is kept in the reconstruction, from which later blocks predict, so the encoder and a
  decoder see the same samples. Coefficients whose inverse transform would leave the ranges
  7.13.2 requires of a conformant stream (a butterfly's result in `r` bits, the ADST4's
  intermediates) are never sent, since decoders needn't agree on them: that trial is coded
  without coefficients instead. Such blocks were seen only on 10-bit pictures of full-scale
  noise at the coarsest quantizer.
- **Bytes per frame:** Annex A requires `CompressedRatio` of at least 0.8 at every level but 31
  and any frame rate: a frame's OBU may take at most 128 bytes plus 1.25 times
  `(width × height × 15) >> 3`. White noise at the finest quantizer takes more, about 2.8 bytes
  per luma sample at 10 bits. The level is claimed in the sequence header before any frame is
  coded, and every temporal unit repeats it, so the encoder keeps the claim true rather than
  falling back to 31 afterwards: a frame past the bound is coded again at a coarser quantizer,
  raising `base_q_idx` by half or by 32, whichever is more, up to 255, and then without
  coefficients, which always fits. Frames claiming level 31 are held to the same bound.
- **Memory:** `Limits::max_allocation` bounds the largest single allocation: the temporal unit,
  at most that frame bound and 64 bytes of other OBUs, or a luma plane extended to whole
  superblocks at 2 bytes a sample, whichever is larger. The tile's buffer grows by doubling but
  never past the frame bound; a tile that would is abandoned and the frame coded again.
  An encoder keeps the planes and the grid of a frame for the next one instead of
  allocating them for each: at most three sets of planes, each of the size a frame takes
  anyway, so the largest allocation stays what it was. The peak does not everywhere: the
  kept buffers stay mapped between frames, where the allocator could give freed ones back,
  and over twelve 1080p encodes the peak fell by 7 to 24 MiB on aarch64 and, on x86-64 with
  glibc, fell by 5 MiB in one, stayed in one and rose by 2 to 8 MiB in ten. A sequence predicts
  from the planes the frame before was reconstructed in, not from a copy, and CDEF writes
  into kept planes. What a kept buffer holds is never read: every sample is written first,
  which a test holds the encoder to by coding a picture after another and alone. A block's
  working vectors are kept from block to block the same way, and a skipped block holds no
  levels (`docs/benchmarks/2026-12-19-av1-buffers.md`, decided 2026-12-19).
  Decided: an encoder gives a frame's reconstruction only when asked
  (`with_reconstruction`), because the copy is a frame of new memory for every frame coded
  and an app that wants the stream never reads it; `Encoded`'s planes are empty otherwise.
  The tests, the fuzz target and the benchmark's check against the decoder ask for it; the
  stream is the same either way (decided 2026-12-19; the numbers are in
  `docs/benchmarks/2026-12-19-av1-reconstruction.md`).
- **Entropy coder:** the mirror of the symbol decoder (8.2): the same interval arithmetic and
  CDF adaptation, bytes given out once no later symbol can change them but by a carry, and the
  end written so the exit process finds its trailing one bit at `n - 15` with zeros after it.
  The bytes go out four at a time, the interval is handed from symbol to symbol by value,
  a bit at even odds has a short way of its own, and neither the CDF update nor the first
  symbol's boundary takes a branch: coding a tile's symbols is one chain no thread can
  share, and each of these measured faster, though the last two take more instructions
  (decided 2026-12-19; every stream is the same).
- **Checking bit-exactness:** `tests/files/make.sh` encodes test pictures at several
  quantizers, and synthetic pictures from one sample to 64 superblocks across, decodes each
  stream with dav1d (which must print nothing), and records checksums of the stream and of the
  decoded frames; `tests/decode.rs` encodes the same pictures and needs both, so a stream that
  changes has to pass through the decoder again. Sequences of key and inter frames go the same
  way through `sequences.txt` and `tests/sequences.rs`: the test pictures, and moving patterns
  (a pan by fractions of a sample, a zoom, and noise that changes every frame) that the script
  and the test both make in integers alone. Each pull request adds what it ran besides: larger
  frames, random sizes, quantizers, key frame intervals and motion, and 1080p clips, through
  dav1d. The fuzz target `av1_encode` encodes short random sequences and reads every unit back
  with Pieria's own AV1 header parser, which follows the references; the decoder check stays
  in the tests.
- **Stage 1:** shown key frames only, at a fixed quantizer (`base_q_idx` 1 to 255, not
  lossless), 8 and 10 bits 4:2:0 (Main profile), one tile, so at most 64 superblocks of 64 × 64
  wide and 2304 in all (5.9.15), counting the partial superblocks at the edges, which allows
  4096 × 2304 but not 4000 × 2359. The level is the smallest of annex A whose picture size,
  width and height limits hold the frame, or 31 (maximum parameters) where none does or a side
  is under 16; its limits on rates and compression depend on the frame rate, which the stream
  doesn't carry (no timing information), so they are the host's to keep. Off and
  signalled off: the loop filter (levels 0), CDEF and loop restoration, the intra edge filter,
  filter intra, superres, film grain, screen content tools. Not used: chroma from luma, angle
  deltas, 64 × 64 and rectangular blocks, transform splits (`TX_MODE_LARGEST`), the identity and
  one-dimensional transform types. The command-line tool has no AV1 command yet; the example
  `av1_encode` encodes raw video to IVF or OBU files for checking and timing, since nothing an
  app runs can use intra-only frames at a fixed quantizer.
- **Stage 2: inter frames.** `Gop` codes a key frame, then inter frames, with a key frame again
  every so many frames, all at the one quantizer. An inter frame predicts from the frame before
  alone: every one of its seven references names slot 0, the only slot it refreshes (a key frame
  refreshes all eight). The sequence header is stage 1's, so there are no order hints, hence no
  motion field from earlier frames and no `skip_mode`, which needs two references; a block
  without residual is coded with the `skip` flag instead. The frame header starts from the
  default CDFs as a key frame does (`primary_ref_frame` none, no frame end update), uses the
  regular eight-tap filter throughout, quarter-sample motion vectors (no
  `allow_high_precision_mv`), no switchable motion modes, no compound references and no global
  motion; the loop filter, CDEF and loop restoration stay off and are signalled off. A block of
  an inter frame is intra, as in a key frame, or an inter block from `LAST_FRAME` of one of the
  modes `NEARESTMV`, `NEARMV` (at each stack index `drl_mode` can reach), `GLOBALMV` (a zero
  vector, the global motion being the identity) and `NEWMV`, which codes the difference from a
  stack entry. The motion vector stack follows 7.10.2 step by step for a single reference
  without the temporal candidates, and is built again when the tile is written, from what was
  coded before each block. Inter blocks are predicted with 7.11.3's motion vector scaling and
  block inter prediction (two passes of `Subpel_Filters` with its rounding, the four-tap filter
  for sides of 4, samples clamped to the reference frame's visible edge), and take one transform
  their size: DCT or ADST each way up to 16 × 16, DCT at 32 × 32, the chroma type following
  luma's as 5.11.40 does. 64 × 64 squares may be coded whole as inter blocks without residual;
  every other block is still 8 × 8 to 32 × 32.
- **Choosing inter blocks:** a block's candidates are the stack's vectors and the motion
  search's, the latter as `NEWMV` from the stack entry whose difference is guessed cheapest.
  Each distinct vector is predicted as the decoder will and coded without residual and with
  it, by squared error plus the Lagrange multiplier times a guess at the bits, and the
  cheapest is set against the best intra block. The motion search, which the specification
  leaves to the encoder, starts from the stack's first two vectors and zero, rounded to whole
  samples, runs a diamond search whose step halves from 16 samples to 1, then tries the eight
  neighbours at half and then quarter samples through the decoder's own interpolation; each
  position costs its sum of absolute differences plus the square root of the multiplier times
  a guess at the difference's bits. Every position tried, refinements included, lies at most
  16 samples past the frame's edges and within the range is_mv_valid allows (each component
  below 2^14 eighths, so 16,376 for whole samples); the tile writer refuses any vector outside
  that range. Motion vector differences are coded as 5.11.32 reads them, without the high
  precision bit.
- **Stage 3: the in-loop filters, each switchable.** `Tools` names the in-loop filters frames
  use. `Encoder::new` and `Gop::new` start with none, coding what stage 2 coded bit for bit,
  so each filter's gain is measured against the same encoder without it; `with_tools` turns
  them on, and the example `av1_encode` takes them by name. A filter is applied to the
  reconstruction once the frame's blocks are decided and reconstructed, as a decoder applies
  it after decoding the tile: intra prediction inside the frame still reads unfiltered
  samples, and the next frame predicts from the filtered ones.
- **The deblocking filter:** the loop filter process of 7.14, step by step, with no loop
  filter deltas, segmentation or delta levels (`delta_lf_present` needs `delta_q_present`,
  which frames here don't use), so each plane and direction filters at its frame level. The
  specification leaves the levels to the encoder. They cost the same bits whatever they are,
  so they are chosen by the squared error of the filtered reconstruction against the source:
  luma's two levels together, by a search from `base_q_idx / 6` that moves to the better
  neighbour at steps of 8, halving to 1, with 0 always tried; then the horizontal level alone,
  with the vertical edges filtered; then each chroma level on its own. The chroma levels are
  coded only after a luma level that isn't 0, so with both luma levels 0 they are 0 too.
  Sharpness stays 0.
- **CDEF:** the CDEF process of 7.15, step by step, on the deblocked frame, with 64 × 64
  superblocks, so one `cdef_idx` per superblock, coded at its first block that isn't skipped,
  or none, and no filtering, where all are. The specification leaves the strengths to the
  encoder. Every 8 × 8 block CDEF would filter is filtered with 32 pairs of strengths (primary
  0, 1, 2, 4, 6, 8, 11 or 15, with each secondary strength), luma and chroma apart, and the
  squared error against the source summed per superblock. Sets of luma and chroma strengths
  are then picked greedily, each new one the pair that lowers the frame's error most with
  every superblock taking its best set; each set is then chosen again for the superblocks
  that took it, twice. Of 1, 2, 4 and 8 sets, the frame takes the one whose error plus the
  Lagrange multiplier times its bits (`cdef_idx` in every superblock that codes one, and 12
  bits a set in the header) is least, so a frame never ends further from its source than
  without CDEF. The damping is 3 up to `base_q_idx` 63, then 4, 5 and 6 every 64, a rule of
  thumb rather than a search. `enable_cdef` is set in the sequence header only with CDEF on,
  so streams without it are unchanged.
- **Loop restoration:** the loop restoration process of 7.17, step by step, after CDEF: stripes
  of 64 luma rows offset 8 up, the deblocked frame read up to 2 rows past a stripe, Wiener and
  self guided filters with the specification's rounding. Units are 64 samples square, or 128
  in frames of 1280 × 720 or more, chroma's the same size in chroma samples (`lr_uv_shift` 0);
  a rule of thumb, since trying each size would multiply the time. The specification leaves
  the choices to the encoder. For each unit, the Wiener coefficients are estimated as the
  separable symmetric filter of unit gain nearest the source by squared error, ignoring the
  rounding: the horizontal and vertical filters solved by least squares in turn, four times,
  then rounded to 1/128 and held to their ranges. Each of the 16 self guided sets is tried,
  its box filters computed exactly and its projection solved by least squares, then rounded
  and held to its ranges; the set with least error is kept. Both are applied exactly as the
  decoder applies them and their squared errors measured. Each plane then takes the type
  (none, Wiener, self guided or switchable) with the least squared error plus the Lagrange
  multiplier times the bits: the units are gone through in coding order, each taking the
  cheapest filter the type allows, its coefficients counted exactly against the plane's last
  unit of the same filter, and its type at the odds of the default CDFs. No plane ends further
  from its source than without restoration. `enable_restoration` is set in the sequence header
  only with loop restoration on.
- **Rate control:** `Gop::with_rate` takes `Rate::ConstantQuality`, every frame at the
  settings' quantizer (the default, as before), or `Rate::TargetBitrate`, bits per second at a
  frame rate. With a target, a key frame's share of the bits is 4 times an inter frame's (at
  most its interval), the shares of an interval adding up to its bits. A buffer counts the
  bits spent past the shares; each frame aims for its share less the buffer spread over the
  next 8 frames, held between a quarter of the share and twice it. The quantizer is the one a
  model predicts for that aim: bits fall as one over the AC quantizer step, scaled by a
  measure of how hard frames of that kind are (bits times step per luma sample), which each
  coded frame moves halfway towards what it measured; before the first inter frame, inter
  frames are taken to be a quarter as hard as key frames. The settings' quantizer is where the
  first frame starts. An inter frame's quantizer moves at most 24 from the frame before, so
  quality doesn't swing from frame to frame; a key frame that takes under half or over twice
  its aim is coded once more at the quantizer the updated model gives, since a key frame
  missed by that much would leave the buffer to inter frames for many frames. The byte bound
  still applies on top. On a simulated encoder whose bits follow a different law, every
  interval of 30 frames after the first three lands within 2% of the target; real streams in
  the tests land within 5%. There is one pass and no look-ahead, so a scene change costs the
  frames after it.
  At preset 5 the controller is steep (decided 2026-12-19; presets 0 to 4 keep their
  streams). Frames of noise take bits that fall far faster than one over the step, and the
  model above then overshoots: on 60 frames of 1080p noise at 10 Mbit/s the key frame was
  coded again at 3.5 times its aim, the frames after it were starved for some twenty, and
  at 2.5 Mbit/s the quantizer swung between two values frame after frame, so the clip
  scored lower at 10 Mbit/s than at 5. A steep controller codes a key frame again finer
  as if its bits fell as the square of the step, no finer than that gives; takes inter
  frames, before the first, to be half as hard as key frames; and measures the power the
  bits fell as from one inter frame to the next, whenever the step moved by a twentieth or
  more, held between 1 and 8 and moved halfway to each measurement. The step then moves
  from the one before by the model's ratio to one over that power, so never further than
  the model asks (`docs/benchmarks/2026-12-19-av1-fast-rate.md`).
- **Stage 4: tiles.** `Encoder::tiled` and `Gop::tiled` take a `Tiling`: uniform spacing
  (about 2^C columns and 2^R rows of equal width and height, as `tile_info( )` divides them,
  held between what the frame needs and what it allows) or explicit column widths and row
  heights in superblocks, refused unless they meet 5.9.15's limits; the tiles shared among 1 or
  more tile groups (one group in the frame OBU, more as a frame header OBU and a tile group OBU
  each, with `tg_start` and `tg_end`); and whether CDFs carry from frame to frame.
  `Encoder::new` and `Gop::new` keep one tile and code what stage 3 coded bit for bit; frames
  past one tile (over 64 superblocks across, or 2304 in all) now code with the fewest tiles
  they need. Each tile is searched as a decoder decodes it: availability (`AvailU`, `AvailL`,
  the above-right and below-left flags of `clear_block_decoded_flags`) and the motion vector
  stack's candidates stop at the tile's edges (`is_inside`), so a tile reads no block of
  another and can be searched apart, from its own part of the reconstruction and grid, put
  into the frame's afterwards. Each tile is then written with its own arithmetic coder from
  the frame's CDFs, its above contexts and loop restoration references cleared; the size of
  every tile but the last of each group takes the fewest bytes (`TileSizeBytes`) the largest
  needs. The in-loop filters run over the whole frame, across tile edges, as 7.14 to 7.17
  apply them. The level claimed also holds the tiles: the smallest whose `MaxTiles` and
  `MaxTileCols` hold them, or 31 where a tile is under 8 samples on a side inside the frame.
- **Carried CDFs:** with `carry_cdfs`, frames are coded with `disable_frame_end_update_cdf` 0,
  and each inter frame names slot 0 as its `primary_ref_frame`, so it starts from the CDFs the
  frame before saved rather than the defaults (`load_cdfs`, the counts set to 0), its
  coefficient CDFs included whatever its quantizer. The frame saves the CDFs its
  `context_update_tile_id` tile ended with: the tile of most bytes, which adapted to the most
  symbols (the first such on a tie). Only `Gop` carries them; `Encoder::encode_inter`, which
  isn't told the frame before's CDFs, starts from the defaults. On the small moving patterns
  checked, carrying saved 1–2% of the bytes; it is off by default so that earlier streams stay
  the same.
- **Stage 4: threads.** `Encoder::with_threads` and `Gop::with_threads` take a
  `pieria_core::Threads`; with one, the default, no thread starts. A frame's search runs as a
  wavefront over the superblock rows of every tile at once: a superblock waits only for the
  one above and to its right in its tile, which with those before it holds everything its
  search reads of the row before (the above-right samples of intra prediction reach at most 64
  samples past the superblock, the motion vector stack one 4 × 4 column past it and 5 rows
  up). Each row works in a band of its own, the row before handing on its bottom sample row
  and 5 grid rows as each superblock is finished, so every superblock is searched from what it
  would read in raster order. Tiles add rows that wait for nothing. The tiles are then written
  in parallel, and CDEF's 64 × 64 blocks and loop restoration's units are measured in
  parallel; the deblocking filter is applied in parallel too, each plane in bands of rows that
  the threads borrow, with nothing copied: a thread filters its band's vertical edges, then
  the horizontal edges inside it, which reach at most 7 rows and so stay in the band, and
  the horizontal edges along the bands' first rows are filtered afterwards on the calling
  thread, edges of one pass being free to go in any order (7.14.1). A band starts 8 luma
  rows below a superblock's first row, where only 8 × 8 blocks have an edge, since along a
  superblock's first row every block has one. An edge's four lines of samples are filtered
  side by side, each step for all four without a branch, in plain Rust the compiler turns
  into vector instructions. The picture is copied in by bands on the threads as well, and
  at preset 5 each superblock searched apart puts its own samples into the frame and finds
  the coarse vectors it starts from, its own and its neighbours', where no thread has yet;
  so threads start four times an inter frame (copying in, the search, the filter, the
  tiles), or five with blocks to try again, where they started nine or ten times (decided
  2026-12-18, in place of bands filtered in copies that day). The
  rest (the deblocking filter's level search, applying CDEF and loop restoration) stays on
  the calling thread. Preset 5 searches an inter frame's superblocks in no order at all
  (see its paragraph below), and sends only the blocks it tries again as intra blocks
  through the wavefront. Every thread count codes the same stream. A row whose thread stops before
  it finishes marks itself abandoned so the rows after it stop waiting, and its tile is
  searched again on the calling thread.
- **Tiles written in two steps** (decided 2026-12-19). Decided: how many tiles a frame has
  stays a choice of the stream, never of the machine or its thread count, so a frame codes
  to the same bytes anywhere; what the threads share is the work inside a tile. A tile is
  one chain of arithmetic coding: each symbol narrows the interval the next starts from
  and adapts the CDF a later one reads (8.2). But which symbols a tile holds, and which CDF
  each is coded with, follows from the frame's decisions alone, since the contexts of 8.3.2
  read the blocks around and never a CDF's values. So on several threads the symbols of a
  tile's superblock rows are found on any thread, each row into a list (`ec::tokens`), and
  the tile's coder goes through its rows in order as they are ready, on whichever thread
  is free, with the tile's CDFs laid out in one list that a symbol names its CDF's place
  in. A row takes from the row before the above contexts of its coefficients and which
  blocks were written as `NEWMV`, superblock by superblock, waiting only for the superblock
  above and to the right as the search's wavefront does; the loop restoration references,
  which run through the tile in coding order but depend on the units alone, are worked out
  for every row first. The one symbol whose odds are a CDF's values, the split of a square
  at the frame's edge, is listed with its partition CDF and worked out by the coder. A
  free thread codes before it finds, the tile with the most symbols left first, since the
  frame is done when its longest chain is; rows are found in turn through the tiles and at
  most four ahead of a tile's coder, so a tile of more rows holds only some at once. A
  list is made of 4 KiB pieces, smaller than any plane, so the largest allocation stays
  what it was. One thread writes each tile straight through, as before, which retires 1 to
  2 % fewer instructions there than two steps would; a frame whose threads stop short is
  written the same way, and so is any error reported. The tests that code on one thread
  and on several now also hold the two ways to the same bytes
  (`docs/benchmarks/2026-12-19-av1-two-step-writer.md`).
- **Preset 5's inter frames coded as one flow** (decided 2026-12-23). On 16 threads a third
  or more of the threads' time went on waiting: a frame's steps ran one after another, each
  as long as its longest chain, a heavy tile's coder or the rows with blocks to try again,
  with nothing for the other threads to do. At preset 5 no step needs the whole of the one
  before. A superblock is searched from the two pictures alone, the filters' strengths come
  from the quantizer, and a row's symbols follow from its blocks and those just above. So on
  two threads or more an inter frame is one set of jobs, handed out as soon as what they
  read is there, to threads started once for the frame (`encoder/flow.rs`): a superblock
  searched, a tile's superblock row tried again as intra blocks, its symbols found, its
  symbols coded, and a superblock row of the frame filtered. A free thread takes a tile's
  coding first, then what brings a coder its rows, then searches, then filters.
  - A row is filtered once it and the rows beside it have been tried again. Deblocking and
    CDEF read at most 8 luma rows past a superblock row and take from there only samples no
    edge further out changes, so a row is filtered alone, in a window with 8 rows more at its
    top and bottom, and put back in the reconstruction's place. Its outermost 8 rows are
    copied first, as they were, for the rows beside it. The second set of planes CDEF was
    made in is not needed.
  - The picture isn't copied whole: each job copies the part it works on, and a superblock's
    samples are checked against the bit depth before it is searched.
  - What one job leaves for others lies behind a lock of its own, with no `unsafe`. A job
    waits inside itself only for the row before in its tile, which was handed out earlier, so
    the first row in hand never waits. A thread that stops short ends the flow, and the frame
    is coded again step by step.

  One thread, key frames, other presets and loop restoration, whose choices need the whole
  filtered frame, go step by step as before, and the tests hold the two ways to the same
  bytes. Every stream is the same (`docs/benchmarks/2026-12-23-av1-flow.md`).
- **Coefficient contexts a block at a time** (decided 2026-12-21). The contexts of
  `coeff_base` and `coeff_br` (8.3.2) add up neighbours coded before the position, which in
  the scans used here are the whole block's levels to its right and below: every one lies
  on a later diagonal, which a test holds the scans to. So they are worked out from the
  block's levels as bytes, a row at a time, with no `unsafe`, in place of one position after
  another from the levels coded so far (`docs/benchmarks/2026-12-21-av1-contexts.md`). The
  streams are the same.
- **Stage 4: vector instructions,** under `simd.md`, where profiling 1080p frames showed the
  time going: the forward transform's two matrix products (a third of the encode before),
  the eight-tap filters of inter prediction, and the sums of absolute and squared differences
  that motion search, mode choice and every trial's distortion take. Each path runs only
  where it measured faster than its scalar twin, found at run time: on aarch64, NEON for the
  filters (1.2 times the twin's speed) and the sums (1.8 times), the compiler's own NEON for
  the matrix products matching hand-written code; on x86-64, SSE4.1 for the matrix products
  (1.7 times) and the sums (1.6 times), its 32-bit multiplication making the filters no
  faster (they have since been written with 16-bit multiplications; see the kernels below).
  AVX2 versions were written but are left out until they can be timed on a processor
  that has one: none was at hand, and code that runs must have shown a gain. A `Level`, the
  proof a processor has an instruction set, is made only by the run-time check, so the
  vector code can't be called without it. The forward transform keeps
  its arithmetic: each output's products are added in the order the plain code added them,
  from -0.0, a multiplication and an addition each (no fused multiply-add), so its
  coefficients, and so every stream, are the same bit for bit on every processor. The sums of
  differences are integers well under 2^53, the same in any order, as `f64` sums before.
  Besides, CDEF's strength search gathers each block's neighbours along its direction once
  instead of for each of the 32 strengths tried, which gives the filter's own results.
- **Stage 4: speed presets.** `Encoder::with_preset` and `Gop::with_preset` take a `Preset`,
  0 to 4. `Encoder::new` and `Gop::new` start at 0 (`Preset::SLOWEST`), every choice tried as
  before, so earlier streams stay the same; `Preset::default()` is what an app wants. A preset
  changes only what is searched, never how a choice is coded:

  | | 0 | 1 | 2 | 3 | 4 |
  |---|---|---|---|---|---|
  | Intra modes tried in full | 4 | 4 | 4 | 2 | 1 |
  | Transform types tried | all, with every mode and candidate | DCT, then all for the best | DCT, then all for the best | DCT, then all for the best | DCT, then all for the best |
  | Try splitting a square coded whole without coefficients | yes | yes | no | no | no |
  | Intra blocks tried in inter frames | always | always | always | always | where the best inter block has a residual |
  | `NEARMV` indices | 3 | 2 | 2 | 1 | 1 |
  | Motion search: first step, refinement | 16, quarter | 16, quarter | 16, quarter | 8, quarter | 8, half |
  | Deblocking level search: last step | 1 | 1 | 1 | 2 | 4 |
  | CDEF strength pairs, rounds of choosing sets again | 32, 2 | 16, 2 | 8, 1 | 8, 1 | 4, 0 |
  | Self guided sets, Wiener rounds | 16, 4 | 8, 3 | 4, 2 | 2, 1 | 0, 1 |

  Each knob's cost was measured alone first: on three frames of each of three synthetic
  1080p clips (ffmpeg's `testsrc2` with temporal noise, and two `mandelbrot` zooms, one in 10
  bits; A, B and C below) at quantizers 90 and 170, against preset 0, its bytes at equal PSNR (from each clip's slope of log bytes
  against PSNR-Y) and its processor time. Not trying to split squares coded whole without
  coefficients saved 40–50% of the time for between -1.7% and +2.2% of the bytes; trying the
  other transform types only on the best mode saved 15–17% for +0.6%; two intra modes in
  place of four saved 15–20% for about +2%; fewer `NEARMV` indices, CDEF pairs, self guided
  sets and Wiener rounds each cost under 0.5% and saved up to 15%. The presets take them in
  that order of cost.
- **The default preset is 2,** the fastest whose bytes at equal PSNR stay within 5% of preset
  0's on average over ten frames of each clip at quantizers 60 to 180: +6.2%, +9.9% and -2.2% on clips A, B and C,
  +4.6% on average, at about a third of the processor time. The bytes given up for each
  halving of the time rise with each preset: about 2% from 0 to 1, 3% from 1 to 2, 4.5% from
  2 to 3 and 6% from 3 to 4.
- **Preset 5, the fast search** (decided 2026-12-18), for apps that encode as they play, where
  `docs/benchmarks/2026-12-18-av1-speed-rule.md` found presets 0 to 4 tens of times too slow:
  they code every candidate in full to compare costs. Preset 5 decides each square of an inter
  frame once, top down, from a motion search that reads the planes directly. The search takes
  the best of the motion vector stack's first two vectors, the vector of the square it is a
  quarter of and zero, each rounded to whole samples, by the sum of absolute differences plus
  the square root of the multiplier times a guess at the vector's bits; moves by a diamond of
  2 samples, then 1; then tries the four half-sample neighbours, taking the mean of two
  samples for the decoder's filter. It stops once the sum is under a sixteenth of the
  quantizer's step (an eighth of its AC step) a sample. A 64 × 64 square is coded whole, without residual,
  if its sum is at most an eighth of the step a sample, and split otherwise. A smaller square
  is coded whole at that same eighth; above it a 32 × 32 square is split, and a 16 × 16 one
  where its worst quarter holds over three eighths of the sum. A square coded whole whose search did not stop early is
  refined once among its vector's four quarter-sample neighbours through the decoder's own
  interpolation, coded as the mode that gives that vector exactly (`NEARESTMV`, `GLOBALMV`,
  `NEARMV` at index 1) or as `NEWMV`, predicted as the decoder will and coded once with the
  DCT, or without residual where that costs less. It is also tried as an intra block only
  where its sum is over twice the step a sample. The deblocking filter's levels are
  `base_q_idx / 6` in every plane, where the level search starts, without a search. That holds
  for key frames too, whose search was otherwise preset 4's at first (see below), as loop
  restoration is and CDEF was at first. Measured on 20 frames of the 1080p clips
  B and C of that benchmark at quantizers 80, 120 and 160, on one thread, against preset 4 by
  bytes at equal PSNR-Y: the thresholds above cost 21 % more bytes for a tenth to an eighth
  of the processor time; splitting at half the step instead of an eighth cost 62 % more; the
  quarter-sample refinement saves 4 % for a tenth to a sixth more time; searching the deblocking levels
  saved under 0.5 % for almost twice the time. The default preset stays 2.
  Since then a square whose sum is at most a third of the step a sample goes without
  residual, its transform not tried: comparing costs coded residuals there that weren't
  worth their bits. On the same clips and quantizers that saved 4 % of the bytes at equal
  PSNR-Y and 13 % of the processor time; with a bit rate to meet, against SVT-AV1 preset 10
  by bits at the same luma SSIM (`docs/benchmarks/2026-12-18-av1-fast-skip.md`), a third
  measured best over the three clips beside a half and a quarter of the step, and one whole
  step worse than none.
- **Preset 5 searches superblocks apart** (decided 2026-12-18). The wavefront held it back:
  a superblock waited for the one above and to its right, so rows that hold most of a frame's
  work could not run ahead, and 16 threads searched a 1080p frame in a third of one thread's
  time. An inter block needs nothing of its neighbours but their vectors, for the motion
  vector stack, so preset 5 gives those up while it searches. Each superblock of an inter
  frame is decided from the two pictures alone, in any order, on any thread:
  - A coarse search first gives every superblock a whole-sample vector: from zero, a diamond
    of 16, 8, 4 and 2 samples over one sample in sixteen of its 64 × 64 samples. A superblock's
    search starts from its own and those of the four superblocks around it, below and to the
    right included, which no search in coding order can read.
  - Inside a superblock the search is as before, with the motion vector stack built from the
    superblock's own blocks alone: a guess at the stack a decoder builds, used to start the
    motion search and to cost a vector. Quarters also start from the vectors of the quarters
    before them.
  - The mode is not decided in the search. The tile's writer, which builds the real stack
    for the contexts anyway, codes each vector as the mode that gives it exactly
    (`NEARESTMV`, `GLOBALMV`, `NEARMV` at index 1) or as `NEWMV` from the first entry.
    Vectors are held to 1,022 samples from zero, so their difference from any stack entry
    can be coded.
  - Blocks predicted badly are coded as inter blocks all the same, then tried again as
    intra blocks, which read the samples around them, in a second pass: a wavefront over
    the superblock rows that hold such blocks, the rest only handing their last sample row
    on. An intra block is kept where it costs less. Threads take the rows a tile at a time
    in turn, every tile's first row before any tile's second (decided 2026-12-19): a row
    waits only on its own tile's rows, so four threads then work in four tiles, where they
    took four rows of one tile, each waiting for the row above
    (`docs/benchmarks/2026-12-19-av1-wave-turns.md`).

  Every thread count still codes the same stream. Key frames are searched as before.
  What it costs is the neighbours' vectors across superblock edges: at the same quantizer,
  0.6 to 1.2 % more bytes and 0.05 to 0.2 dB less luma SSIM on 20 frames of the 1080p clips
  B and C. The numbers against SVT-AV1 are in
  `docs/benchmarks/2026-12-18-av1-fast-apart.md`.
- **Preset 5 decides a key frame's squares once** (decided 2026-12-18). Preset 4's
  search codes every square of a key frame several ways to compare costs, which preset 5
  has no time for. Now each square is decided top down, in the wavefront as before: its luma is predicted from the samples
  reconstructed around it with seven modes (`DC_PRED`, `V_PRED`, `H_PRED`, the three smooth
  modes and `PAETH_PRED`), and the one nearest the source kept, by the sum of absolute
  differences plus the square root of the multiplier times a guess at the mode's bits. A
  32 × 32 or 16 × 16 square that mode predicts within three sixteenths of the quantizer's
  step a sample is coded whole, others are split, down to 8 × 8. A block is coded once: luma
  with that mode and the DCT, chroma with the same mode and the transform type it implies.
  Measured on the first frame of the 1080p clips A, B and C at quantizers 40, 80, 120, 160
  and 200, on one thread, against preset 4's search by bytes at the same luma SSIM, and by
  the instructions the whole encode retires: +1.0 %, +2.9 % and +5.0 % of the bytes for 3.2,
  3.2 and 3.8 times fewer instructions. What was tried on the way, at two sixteenths of the
  step: all thirteen modes, the luma transform type the mode implies and chroma's own best
  mode cost +6.7 %, +12.6 % and +11.0 %; leaving out the six modes at other angles alone
  brought that to +5.7 %, +9.7 % and +8.8 % (the sum of absolute differences picks them
  where their bits don't pay), the DCT alone to +6.2 %, +12.1 % and +10.1 %, and chroma
  taking luma's mode to +5.9 %, +11.7 % and +10.7 %; the three together to +3.9 %, +3.1 % and
  +4.5 %. With them, one sixteenth of the step cost +3.9 %, +6.5 % and +6.7 %, four
  +1.5 %, +4.2 % and +6.5 %, six -3.3 %, +12.2 % and +14.9 %. The best of the four
  transform types for luma would save 0.8 to 2 % more for 22 to 45 % more instructions, so it
  is left out. Blocks of inter frames tried again as intra blocks are still coded as
  preset 4 codes them. The numbers against SVT-AV1 are in
  `docs/benchmarks/2026-12-18-av1-fast-key.md`: with a bit rate to meet, clips B and C keep
  their bits at the same SSIM within a point, and clip A, whose score hardly depends on the
  rate, goes from fewer bits than SVT-AV1 to more, which that note looks into.
- **Faster kernels with the same streams** (decided 2026-12-18), found by profiling preset 5
  on one thread; every preset codes what it did, byte for byte:
  - **The inverse transform on four rows or columns at once** (`transform/lanes.rs`). The
    steps of 7.13.2 are written once, over a trait, for one row in 64 bits as before and for
    four in 32 bits each, which the compiler turns into vector instructions; no `unsafe`.
    Thirty-two bits hold every value up to and including the first that breaks a range
    7.13.2 requires, after which the result is thrown away either way, so both give the
    same verdict and, in range, the same residual; the tests and the `av1_simd` fuzz target
    hold them to that. Rows of four that are all zero are left out. Coefficients beyond
    the clamp of 7.12.3, which the encoder never makes, go through the single transform.
  - **The quarter-sample refinement predicts less.** The three vectors of its five that share
    a column share the interpolation's first pass, made once over the rows any of them
    needs, and the prediction of the vector it settles on is handed to the block's coding in
    place of predicting it again.
  - **The eight-tap filters on x86-64** multiply 16 bits by 16 (`PMADDWD`), two taps a
    multiplication, on values narrowed to 16 bits: exact while every value is a signed 16
    bits and the taps' magnitudes add up to 2^15 at most, which is checked on every call,
    the twin taking the rest. Inter prediction's values always pass (samples of 10 bits; a
    first pass between -3,580 and 19,949; taps of 184 together). Timed on the x86-64
    machine without AVX with taps known only at run time, as inter prediction has them: 1.2
    times the twin's speed on 8 × 8 blocks, 2.9 on 16 × 16, 3.5 on 32 × 32 and 4.3 on
    64 × 64, and 8 to 14 % off a one-thread encode of 20 frames of clips B and A. (With the
    taps written into the timing's code, as `time_each_level` has them, the compiler builds
    them into the twin's loop, which is then the faster of the two; no caller has that.)
  - **The NEON filters skip taps that are zero,** of which the regular filter has two or three, and
    store four lanes at once.

  Together, on one thread: 16 and 18 % less processor time on the x86-64 machine for 20
  frames of clips B and A at quantizer 100, and 7 to 11 % less on aarch64 for clips A, B and
  C and for key frames. Tried and left out: the sums of absolute differences of the motion
  search in fixed chunks of 8 or 16 samples, which the compiler's own code for the plain
  loop beat or matched. The numbers against SVT-AV1 are in
  `docs/benchmarks/2026-12-18-av1-kernels.md`.
- **Levels and inverse transforms several at a time** (decided 2026-12-21), with the same
  streams from every preset (`docs/benchmarks/2026-12-21-av1-levels.md`):
  - **Quantizing and trimming are one step.** A level of ±1 not worth the bits it takes when
    it isn't the block's last isn't worth the more it takes when it is, so those go as the
    levels are made, and only the block's last levels are walked back over. The rule is the
    `f64` arithmetic it was and decides every level; SSE4.1 code guesses four at a time in
    `f32`, whose error is bounded, and leaves a coefficient too near an edge between two
    levels to the rule (`simd/quant.rs`).
  - **The inverse transform on eight rows or columns in 16 bits** wherever 7.13.3 holds
    their values to 16: both passes at 8 bits and the columns at 10, from 8 × 8 up. No
    `unsafe`; the compiler makes the vector instructions.
  - **A level's bits in the estimate come from a table** worked out with the same formula,
    in place of a logarithm for each level over 2.
- **Preset 5 takes CDEF's strengths from the quantizer** (decided 2026-12-18). Measuring four
  pairs of strengths on every block and then filtering on one thread doubled preset 5's time
  on clip B, so CDEF was left out of its comparison with SVT-AV1. Preset 5 now measures
  nothing: one set for the frame, luma with a primary strength of a sixteenth of
  `base_q_idx`, rounded, 15 at most, and a secondary strength of 2; chroma is left as it is.
  Every 64 × 64 block that codes a `cdef_idx` takes the set. Measured on 60 frames of the
  1080p clips A, B and C at quantizers 60, 100, 140 and 180, by bits at the same luma SSIM
  against no CDEF: -3.3 %, -8.3 % and -6.8 %, where the four pairs measured gave -2.9 %,
  -7.5 % and -6.4 %. Tried beside it, each as one set for every frame: luma 6 and 2 gave
  -2.1 %, -7.6 % and -6.3 %, and with chroma 6 and 2 too -2.7 %, -7.8 % and -6.4 %; luma 6
  and 0, a third of the filter's work, -1.7 %, -5.7 % and -4.4 %; luma 4 and 2 -3.2 %,
  -7.5 % and -5.4 %; luma 11 and 2 with chroma 0 and 2 -0.3 %, -8.6 % and -7.3 %; and a
  primary strength of three sixty-fourths of `base_q_idx` -3.3 %, -8.3 % and -6.1 %. The
  score is luma's, so it says nothing for or against filtering chroma.
  CDEF itself runs on the frame's threads at every preset: a block is filtered from the
  deblocked frame alone, so each thread filters the blocks of a band of rows a superblock
  tall, and a plane whose strengths are all zero is not gone through. A block whose
  neighbours all lie inside the frame is filtered a row at a time in 16-bit arithmetic,
  reading only the neighbours whose strength isn't zero; the samples are the same. The
  numbers against SVT-AV1 are in `docs/benchmarks/2026-12-18-av1-fast-cdef.md`.
  That filter has NEON and SSE4.1 code beside its twin (`simd::cdef`, decided 2026-12-19),
  as the compiler left the plain loop one sample at a time on both: a block of 8 × 8 with
  twelve neighbours takes 153 ns against 1,055 ns on aarch64. The fast motion search's sums
  of absolute differences, taken straight from the planes, go through a block in one call
  (`simd::rows`), with SSE2 code on x86-64, where the compiler's own widened four samples
  at a time; on aarch64 the compiler's code for the twin stays, hand-written NEON a row at
  a time having measured slower. A block that reaches above or below the reference reads
  whole rows from its first or last row, where every sample was clamped on its own, which
  the frame's last row of superblocks paid for on every vector tried. And a vector's sum
  stops once it can no longer cost less than the best so far: the search only asks whether
  it does, so no choice changes. Every stream is the same
  (`docs/benchmarks/2026-12-19-av1-hot-loops.md`).
  The deblocking filter works on two edges at once (decided 2026-12-19). An edge of four
  lines was filtered in 32-bit lanes that the compiler turned into vector instructions, its
  samples put together one at a time. Nearly every edge lies beside another filtered alike:
  a luma block is 8 × 8 or more, and chroma's 4 × 4 blocks under one luma block mostly
  share their neighbours' sizes. So the vertical edges of two rows are found in step, each
  row's from left to right, and a horizontal edge with the one beside it, and where both
  are filtered at one size they go through the filter as eight lines in 16-bit lanes
  (`simd::deblock`), which hold every value the filter makes of samples of 10 bits. That
  filter has NEON and SSE4.1 code beside its twin: the samples go from the plane's rows
  into registers, turned over there where the lines are rows, and the wide filters carry
  their sums from one sample to the next. Edges of one pass may be filtered in any order
  and a line reads its own samples alone, so the samples are the same, and so is every
  stream (`docs/benchmarks/2026-12-19-av1-deblock.md`). The same note measures what a
  frame's steps pay for starting their own threads: a set of workers kept for the frame
  would save 6 to 9 % of an encode at 2.5 Mbit/s on 16 threads and nothing measurable on
  4, and would need each step's samples handed over by ownership or through locks. Decided
  2026-12-19: not built. Since 2026-12-23 preset 5's inter frames start their threads once,
  not to save those starts but to let the steps overlap (the flow, above).
  Blocks of 8, 16, 32 and 64 samples a side, the sizes the search measures, have code of their
  own for each size, NEON and SSE4.1 (decided 2026-12-19): a row is a fixed number of
  registers read from its plane's row without a check for each, and the sums stay in a
  register between looks at the bound. Finding and bounding each row was the cost, more than
  the differences. On x86-64 the blocks of 8-bit pictures are summed from bytes, sixteen
  samples a step with `PSADBW`, though the planes hold them in 16 bits: a reference the
  encoder reconstructed itself holds no sample past the bit depth, and every sample of a
  picture is checked against it on the way in. A reference a caller hands to
  `Encoder::encode_inter` is not taken on trust and is summed in 16 bits. Every stream is the
  same (`docs/benchmarks/2026-12-19-av1-block-sums.md`).
  The search of a block works on samples of 16 bits, as the planes hold them (decided
  2026-12-21): sources, predictions and reconstructions were widened to 32 bits, which
  halved what a register holds and copied every reference block before it was filtered. The
  eight-tap filters read the reference plane in place where the block's window lies inside
  it, keep the first pass in 16 bits, and at 8 bits compute it in 16 bits throughout with
  taps halved, which being even lose nothing. The refinement stops a vector's sum where it
  can no longer win, as the search before it does. Every stream is the same
  (`docs/benchmarks/2026-12-21-av1-16-bit-search.md`). The vector code
  for 32-bit samples, which nothing but its own tests ran any more, is gone (decided
  2026-12-22); the plain filters and the plain sum of squares stay for the tests alone
  (`simd/plain.rs`), as what the 16-bit code is held to.
- **For `transcode`** (decided 2026-12-30): `with_signal` on `Encoder` and `Gop` has the sequence
  header say the colours (`color_description_present_flag`), the range and the chroma's place, and
  claim at least a given level, for a host that knows the frame and bit rates; an `av1C` record says
  the same. `Gop::start_group` makes the next picture a key frame, the interval counting from
  it. Neither changes how a frame is coded, and a stream that asks for neither is what it was.
- **Preset `LIVE`, the fast search with its choices weighed** (decided 2026-12-30). Preset 5
  settles a block from its sum of absolute differences against the quantizer's step: a
  64 × 64 square within an eighth of the step a sample is coded whole without residual, and a
  block within a third goes without its transform tried. Those bounds were measured on
  synthetic clips by bytes at equal PSNR. On film they fail where pictures are dark or change
  slowly: every difference is small against the step, so nothing is coded, and the errors
  add up from frame to frame. On cuts of a film at 720 lines and 1.5 Mbit/s that cost 8.6 and
  19.7 points of VMAF against SVT-AV1 at preset 10 at equal bytes, with faces smeared and
  backgrounds left behind (`docs/benchmarks/2026-12-30-av1-live.md`). `Preset::LIVE` keeps
  preset 5's order of work (superblocks apart, one flow of jobs) and changes what decides:
  - a block goes without residual where coding it costs more than it gains, by squared
    error and the multiplier, after its transform; the transform is left untried only within
    a thirty-second of the step a sample, and a 64 × 64 square is coded whole without residual
    only within a twenty-fourth;
  - a square of 32 × 32 or 16 × 16 is coded whole up to one step a sample: one transform of
    its size took fewer bytes at the same quality than its quarters each with a vector;
  - four quarters that end up predicted alike without residual are joined into one block of
    the same samples;
  - a block is tried again as an intra block past one step a sample, not two;
  - the multiplier is half the others' (0.065 of the squared step), measured as the bounds
    were: on three film clips at two quantizers each, by bytes at equal VMAF and at equal luma
    SSIM against SVT-AV1's own curve. Halving it took a third off the bytes at equal VMAF; a
    fifth and a tenth of the first value gave no more;
  - the forward DCT is worked out in few steps (`forward/quick.rs`), which gives the
    coefficients of the DCT itself, a few parts in ten thousand from the matrix that inverts
    the decoder's transform;
  - the motion search begins on small copies of the reference (`coarse.rs`): a superblock's
    vector is looked for at every place within 48 samples
    on means of 8 × 8, and each quarter's around it on means of 4 × 4. The first search, on
    every fourth sample, took texture for a match.

  Its kernels (decided 2026-12-30, `docs/benchmarks/2026-12-30-av1-kernels.md`), each of
  which gives the levels, sums or samples the step before it gave, so that a stream of 8
  bits is byte for byte what it was:
  - a block's levels come straight from its samples (`forward/quick`): the DCT halves down
    to four rows, written out, with one product a difference; the levels and the end of the
    block are made in the same pass, in `f32`, a coefficient counted in steps. After the
    pass down the columns, a row whose values added up without their signs stay under what
    a level takes holds none, so the pass along the rows, the levels, the dequantizer and
    the inverse transform go through the first four, eight or sixteen rows where the rest
    are such. Every step is one sum or one product a lane in a fixed order, so the levels
    are the same on any processor. Streams of 10 bits changed by 4 bytes in ten thousand,
    their scores the same;
  - a picture of 8 bits is searched on bytes: the reference's copy, kept beside its small
    copies with 96 samples more on every side that repeat the frame's nearest, and the
    superblock's own. A block's sum of absolute differences takes sixteen samples a
    register with NEON and SSE4.1 and thirty-two with AVX2;
  - AVX2 code is in for those sums though no processor at hand runs it: it is held to its
    twin under emulation by the tests and the fuzz target, and a function that has it asks
    the processor each time. This takes the place of leaving AVX2 out until it is timed;
    the timing on a processor that has it is still owed. Decided 2026-12-31: AVX2 code
    also for the eight taps and CDEF on bytes, the sums and the taps' second pass on 16
    bits, and the plain code of the live preset's transforms, compiled a second time.
    Timed in whole jobs on such a processor, each of them pays, a tenth off the jobs of
    8 bits together; the same for four smaller steps didn't, and isn't in the code
    (`docs/decisions/simd.md`, `docs/benchmarks/2026-12-31-av1-lean2.md`);
  - the small copies are searched a row of eight or sixteen places at once; CDEF's
    direction takes a row of a block at a time; the second pass of the eight-tap filter has
    NEON code; the end of a block is the largest place in the scan of a level that isn't
    zero;
  - a block of CDEF at the frame's edge is gathered with its neighbours in a window of its
    own, those outside the frame marked, and filtered in registers by a second form of the
    vector code that counts a marked neighbour as the sample itself; a block whose only
    level is its first is inverted by two transforms of one row;
  - a block's rows are read through one check a block (`simd::held`, `simd.md`) by the sums
    of bytes and of samples and by CDEF, whose kernels also make each tap's numbers once a
    block; the 16-bit inverse transform goes through its steps as a list made once, with
    their places and cosines;
  - a block's remaining trials aren't made once those made cost what the block costs
    without residual, at every preset: a trial costs nothing or more;
  - a frame's threads are started as a tree, two by each thread, and a thread takes up to
    four superblocks to search before it asks for more.

  It isn't a number `Preset::new` gives, and `Preset::FASTEST` stays 5: their streams differ,
  and preset 5's are recorded. A `Gop` at `LIVE` keeps the small copies of the frame it
  predicts from. Where every level of a block's last rows must be zero, each coefficient
  being under its step less the rounding, those rows aren't gone through, which gives the
  same levels.
  Its inter frames go through a path of their own (decided 2026-12-31,
  `docs/benchmarks/2026-12-31-av1-lean.md`), `crate::lean` and `encoder/flow/lean`, where
  a `Gop` codes them; key frames, frames with loop restoration and
  `Encoder::encode_inter` keep the path of the other presets, and a test holds the two to
  the same bytes and samples:
  - the frame before is kept in planes of the samples' own size, bytes at 8 bits, with
    borders of 96 luma samples that repeat the frame's nearest, so that a block is read
    where it lies wherever a vector points; a superblock of the picture is copied into
    such samples, with its means for the coarse search, by the first thread that reads
    it;
  - a superblock is searched in buffers its thread keeps from one frame to the next, and
    put into the frame in one copy. Nothing here is `unsafe`: a row of the frame is
    lent to one thread at a time, for that copy;
  - the inverse transform reads the levels turned about, as the forward transform leaves
    them, dequantizes as it reads, and adds its columns' results to the prediction;
  - the eight-tap filters and CDEF have kernels for bytes (`simd::taps::bytes`,
    `simd::cdef::bytes`), each with a twin;
  - a superblock row's filters go in up to four parts of its columns, each a job, with
    two 4 × 4 columns more either side as a row has two rows more: a frame's last rows
    then keep every thread at work. The job that finishes a row makes its part of the
    small copies and fills its borders;
  - the blocks tried again as intra blocks and the deblocking filter work in 16 bits, in
    windows copied from the frame.

  Four of its choices changed with that (decided 2026-12-31), each measured on four clips
  at two quantizers by the bytes that give the same VMAF and the same luma SSIM, and both
  paths take them: CDEF's primary strength is half what the quantizer gives (4.1 points
  fewer bytes at the same VMAF, 0.9 at the same SSIM); a block tried again as an intra
  block takes the DCT alone; a block goes without its transform tried within a
  twenty-fourth of the step a sample, not a thirty-second; a vector is refined to quarter
  samples past a twelfth of the step, not a sixteenth. Together 3.7 points fewer bytes at
  the same VMAF and 0.5 more at the same SSIM. Whatever saved more time cost SSIM, and
  wasn't taken: the note has each.
  Measured and not taken (2026-12-31, `docs/benchmarks/2026-12-31-av1-lean2.md`): frames
  of two kinds in shown order. A coarser frame that is no reference costs 12 to 21 % more
  bytes at the same quantizer; a finer frame every fourth with rate control that knows
  the two kinds loses 4.9 points of bytes at the same VMAF at equal bytes and gains none
  at the same SSIM. A choice that moves the bytes by more than a few in a hundred is
  measured at a bit rate: against another encoder's curve at constant quantizers, spending
  more bytes alone shows as a gain.

  Where its bits go (decided 2026-12-31, `docs/benchmarks/2026-12-31-av1-weigh.md`), each
  step measured at bit rates on four clips of film against SVT-AV1 at preset 10:
  - chroma is coded 25 quantizer indices finer than luma (`DeltaQUDc` and `DeltaQUAc`, which
    hold for V too), because half to three quarters of its blocks had no level; its
    deblocking levels are half as strong again;
  - a lone last level of ±1 must save 9 bits' worth of error, not 3.5, and a block with
    residual must beat the one without by 20 bits, because both took fewer bytes at the same
    VMAF, SSIM and luma PSNR;
  - rate control gives a key frame three shares, not four, and pays its buffer back over 48
    frames, not 8, because a steadier quantizer scored higher at the same bytes;
  - which planes of a block get a transform tried follows from sums of the differences over
    squares of 8 × 8 (`crate::lean::left`) and no longer from the sum of absolute
    differences: the sums tell a block whose levels won't pay from one whose will far
    better, because noise nearly vanishes from them. Fine detail does too, so a plane with
    more than 0.03 of a squared step of error a sample is always tried;
  - a vector is refined to quarter samples past a sixth of the step, not a twelfth, and a
    64 × 64 square goes whole within a thirty-second, not a twenty-fourth.

  Together, in the bytes that give SVT-AV1's score: 3.6 points fewer by VMAF, 0.9 by luma
  SSIM, 4.2 by luma PSNR and 63 by chroma PSNR, for 11 % fewer instructions.
  Measured and not taken: a quantizer for each superblock, finer where the picture is flat
  (1 point by SSIM for 1 by VMAF) or where later pictures inherit it (1.3 points by VMAF and
  2.8 by SSIM with four pictures held back, for a search about as dear as the one there is);
  a quantizer for chroma that closes the gap to SVT-AV1 whole, which costs more by the other
  scores than it is worth.
- **No pyramid** (decided 2026-12-30). Frames coded out of their shown order were built and
  measured, and are not in the code: groups of 2 to 16 pictures with order hints, the last
  coded first and hidden (`show_existing_frame` at its turn), the ones between predicting
  from the frame before, the frame after or both averaged, with the motion vector stack and
  the compound modes for two reference frames, each further down at a coarser quantizer.
  Every depth decoded in dav1d and in `pieria-av1dec` to the encoder's reconstruction. At
  equal VMAF against each picture from the one before, groups of 2 took 7 % more bytes,
  groups of 4 16 % and groups of 16 36 %, and 11 to 16 % more instructions. With the last
  frame of a group of 8 ten index steps finer and each level ten coarser, a hard clip came
  to the same bytes at the same PSNR as flat coding (124 kB against 126 kB for 8 pictures at
  43.5 dB) and lost a little by VMAF to the pictures' uneven quality. A frame 8 pictures from
  its reference cost three times a frame next to it, which is what the frames between
  saved; they are not near free, as each of their blocks searches two frames and codes its
  vectors as differences. Steeper ladders were worse (38 to 57 % more bytes), frames between
  without residual far worse (150 %), and a frame every eighth kept as a second reference
  without reordering took 3 to 6 % more bytes by VMAF. What would change it: skip mode,
  vectors taken from frames already coded, and cheaper frames far from their reference
  (`docs/benchmarks/2026-12-30-av1-live.md`).
- **Preset `LIVE` in groups, the pictures between from two others** (decided 2026-12-31,
  `docs/benchmarks/2026-12-31-av1-between.md`). This takes the place of the pyramid tried
  and taken out the day before, whose syntax it keeps. `Gop::with_between` has a sequence
  at `LIVE` code its pictures in groups of up to 2, 4 or 8; `Gop::push` then takes pictures
  and gives the temporal units that are ready, each showing one picture in the order they
  came, and `Gop::flush` codes what waits. `Gop::start_group` still puts a key picture
  where it is asked for: the pictures held back are coded first, in smaller groups. A
  sequence without groups codes the bytes it did, and only streams with groups have order
  hints in their sequence header.
  - A group's last picture is coded first, from the last of the group before, and hidden
    (`showable_frame`); the pictures between are coded from the frame shown before them
    and the frame shown after, halfway first; the hidden frames are shown in their turn
    (`show_existing_frame`). A unit holds the hidden frames coded before the picture it
    shows. The frames others predict from take three reference slots in turn and one for
    each level between; a frame nothing predicts from refreshes none.
  - A block of a frame between predicts from `LAST_FRAME`, from `BWDREF_FRAME` or from
    both with their predictions averaged (7.11.3.1, each rounded with `InterRound1` 7),
    its reference frames, compound mode and vectors coded with the contexts of 8.3.2 and
    the stack of 7.10.2 for two frames, without the motion field of earlier frames. A
    block that takes both with the stack's first vectors and has no residual is coded in
    skip mode (`skip_mode_present`), which the tile's writer decides as it decides modes.
  - Each coded frame keeps the vector of every 8 × 8 block. A block of a frame between
    starts from the vector at its place, scaled by the frames' distances, the stack's first
    pair, its parent's vectors and zero, tried on both frames and on their mean; each frame
    is searched only where none predicts within a sixteenth of the step a sample.
  - A frame nothing predicts from is coded at 1.4 times the step of its group's last
    frame, and one between that others predict from at 1.15. What the first leaves out is
    not carried on, so its bounds are looser: a 64 × 64 square whole within a twelfth of
    the step a sample, the transform untried within an eighth, intra blocks tried past
    three steps. The encoder doesn't filter it and makes no small copies or borders of it,
    unless its reconstruction is asked for; the stream says its filters as for any frame.
  - Such frames are coded behind the others: on half as many threads as the sequence was
    given, which take a job only while fewer than all of the sequence's threads are at work
    on the frames others wait for. Up to three groups' are in hand at once, so units come
    out up to three groups later. One thread codes them in turn. Every thread count codes
    the same stream.
  - The rate's state picks one quantizer a group, counts the group at once with the
    frames still to code at the share of the first frame's bits such frames last took, and
    settles the difference once they are coded.
  - A group's size follows its pictures. Where the search leaves a sample of a group's last
    picture more than 2.0 at 8 bits (the 64 × 64 blocks' sums of absolute differences over
    the picture's samples), the next group holds half as many pictures, and under 1.2
    twice as many, up to the size asked for; after a key picture at most 2. Pictures full
    of grain are so coded each from the one before, which measured better for them.
  - Measured on two film clips against each picture from the one before: 9 to 11 % fewer
    cycles on one thread, 3 to 10 % less wall time on 12, the bytes at the same luma SSIM 18 points nearer SVT-AV1's, at
    the same chroma PSNR 42 points, at the same VMAF 7 points further. Two clips with grain
    stayed within 2 points on VMAF and gained 1 to 16 on the others. Groups of 4 and 8
    measured no better than 2. `transcode` asks for groups of 2.
- **What the time went on besides coding** (decided 2026-12-31,
  `docs/benchmarks/2026-12-31-av1-live-speed.md`). With the kernels in vector code, about
  half of the rest of the gap to SVT-AV1 lay between the kernels:
  - **Threads stay** (`src/crew.rs`). A frame takes a millisecond or two on sixteen
    threads, and starting and ending them for each took a fifteenth of the processor time.
    The threads of a sequence now wait for the next frame's jobs. What a frame's jobs read
    lies on the stack of the thread that codes it, which a thread that outlives the frame
    can't borrow in checked Rust, so the module takes the lifetime off the borrow: one
    `transmute`, the crate's only `unsafe` outside `simd`, under `#[expect(unsafe_code)]`.
    It is sound because `Crew::share` neither returns nor unwinds before every thread that
    began the work has left it, and lets none begin after: a guard's drop sees to both. One
    thread, or a frame of one job, goes without the crew, and a test and Miri run the crew
    with work that panics.
  - **A picture is read where its holder has it.** `Gop::push_planes` takes over planes in
    samples of their own size, and `Gop::push_shared` a picture of 8 bits that a decoder
    also holds (`pieria_videnc::picture::Shared`, as the H.264 and H.265 encoders take
    them), its rows as far apart as they are there; superblocks inside the picture are read
    from it and only those past its edges copied. Copying each picture on the thread that
    codes the frames held every frame back by a third of a millisecond.
  - **Less written and moved**: a grid of 12 bytes for 8 × 8 samples where it was one for
    each 4 × 4, levels held to the last row that has any, one pass for the sums that say
    whether a transform is worth trying.
- **Later stages,** as planned: (3) the deblocking filter, CDEF and loop restoration, and rate
  control; (4) tiles, threads, SIMD with safe twins and speed presets; then quality and speed
  against SVT-AV1. The speed rule (`speed-and-memory.md`) holds: apps keep CPU AV1 encoding
  on ffmpeg until this encoder is faster than SVT-AV1 at equal quality and uses no more
  memory. `transcode` offers it since 2026-12-30, for hosts without SVT-AV1; it uses a fifth of
  the memory. Decided 2026-12-31: whole jobs now take SVT-AV1's time or less, at 8 and 10
  bits, with AVX2 and without (`docs/benchmarks/2026-12-31-av1-live-speed.md`). What is
  still behind: luma SSIM and chroma at equal bytes, and at 8 bits the processor time on a
  processor with AVX-512, which SVT-AV1 has code for and this encoder doesn't.

Why: AV1 encoding on the CPU was the job left to ffmpeg without a replacement. The Rust
encoder that passed vetting, rav1e, was slower than SVT-AV1 at every setting a timing trial
tried, so adding it wouldn't meet the speed rule; an encoder of Pieria's own can be shaped around
its threads and its GPU paths and owes nothing to another codebase. Writing it from the
specification alone, with decoders only as black boxes, keeps it free of any question of being
derived from another encoder.

Date: 2026-12-12
