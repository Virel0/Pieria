Decision: Pieria decodes AV1 on the processor in its own crate, `pieria-av1dec`, written from
the AV1 Bitstream & Decoding Process Specification (version 1.0.0 with errata 1, as the
Alliance for Open Media publishes it), with no other decoder's or encoder's code read, so
servers with no usable GPU can transcode it. It reuses `pieria-headers` for everything before
the tile data: OBUs, sequence and frame headers, tile groups and the reference slots
(`av1-obus.md`, `av1-frame-headers.md`, `av1-stream.md`). Its first stage decoded on one
thread in safe Rust and aimed at being right; vector code and threads came after it, and the
video jobs of the command line take it (`av1-cpu-path.md`). It was built in three parts, each
checked on its own: intra frames, then inter frames with intra block copy, then the loop filters,
superres and film grain.

- **Scope:** the Main profile, 4:2:0 and monochrome at 8 or 10 bits.
  Intra: superblocks of 64 and 128 samples with every partition type and block size; every
  intra mode with its angle deltas, the intra edge filter and its upsampling, filter intra,
  chroma from luma and palettes with their colour caches; intra block copy. Inter: every
  reference frame and pair of them, the stack of candidate vectors with the motion field's
  temporal candidates, new vectors at every precision; the regular, smooth, sharp and bilinear
  interpolation filters, one for each direction; reference frames of another size; overlapped
  motion compensation; local warps and global motion; two predictions averaged, weighted by
  distance, or blended by a wedge or by their difference; inter-intra prediction with smooth
  masks and wedges; skip mode. Both: every transform size from 4 to 64 samples, square and
  rectangular, alone or in a tree, with the DCT, ADST, flipped ADST, identity and
  one-dimensional types and the Walsh-Hadamard transform of lossless blocks; quantizer
  matrices, segments (read, or predicted from the frame before), and deltas of the quantizer
  index and of the loop filter level; tiles; frames smaller than the sequence's size, reduced
  still picture headers, switch frames, error resilient frames, and frames decoded but shown
  later (`show_existing_frame`). After a frame's tiles: the deblocking filter with its
  levels by segment, reference frame and mode; CDEF; superres; loop restoration with the
  Wiener and self guided filters; and film grain.
- **Film grain is added by default,** as the stream means its frames to be seen, to a copy
  of the frame handed on: the frames kept for prediction never have it.
  `Decoder::set_film_grain(false)` hands frames on without it, for a caller that grains them
  itself or wants what the stream predicts from, and `Frame::grain_left_out` then says which
  frames asked for some.
- **Frames larger than the sequence's largest are decoded** at their own size, though 6.8.4
  forbids them: SVT-AV1 writes them with superres at sizes that aren't a multiple of 8
  (`docs/observations/av1-cpu-decoder.md`), and refusing them would leave such a file without
  pictures. `Limits` bound them as any frame.
- **Layers:** the temporal layers of the operating point chosen (`Decoder::set_operating_point`,
  the first by default) are decoded and the others' OBUs passed over, as `pieria-headers`
  reads them. An operating point with more than one spatial layer is refused as unsupported,
  and so is one the sequence header doesn't list.
- **Refused as unsupported** (`Error::Unsupported`), as the first frame needing it comes: the
  High and Professional profiles (so 4:4:4, 4:2:2 and 12 bits), large scale tile decoding,
  and operating points with several spatial layers. After a refusal the stream is over for
  that decoder: the unit's headers were taken and its frame was not.
- **The tables are shared, the processes are not.** The specification's tables (default CDFs,
  scans, the conversion tables of block and transform sizes, filter taps, quantizer steps and
  matrices, film grain's noise) are a crate of their own, `pieria-av1-tables`, copied from the
  specification's text by a script that stands beside them: a table is data every
  implementation must hold, treated as the tables Pieria already holds from other
  specifications are, and worth holding once. `pieria-av1enc` keeps its own copies of the
  tables it uses for now and should take the crate's instead. The processes the encoder also
  runs to reconstruct what it codes (inverse transforms, intra prediction, and later inter
  prediction and the loop filters) are written again in the decoder rather than shared: two
  readings of the specification check each other, and the tests decode the key frames and
  inter frames the encoder codes and compare them with the encoder's own reconstruction,
  sample for sample.
- **Three mistakes of the table script were found by decoding**, none by reading, and it now
  checks for each kind: `Mode_To_Txfm` had taken the names in its comments for entries,
  `Coeff_Base_Pos_Ctx_Offset` had taken the two halves of each sum for two entries, and
  `Warped_Filters` had lost the signs the specification's text sets apart from their numbers.
  The script refuses a table whose shape isn't the specification's, a minus sign it can't
  join to a number, and interpolation filters whose taps don't sum to 128. The quantizer
  matrices are written as the 30 symmetric 32x32 matrices and the 30 32x16 ones the others
  derive from (9.5.2), a third of the specification's 100,320 entries, after the script checks
  that the derivation gives back every one of them; a test checks the derived table's CRC-32
  against the specification's.
- **Output** has the shape the GPU decoders hand on: each frame shown, at its upscaled width
  and frame height, as NV12 at 8 bits and as P010 at 10, with its number among the frames
  shown, the size the stream asks it to be shown at, and the tag of the unit that showed it
  (`Decoder::set_tag`). A monochrome frame's chroma is mid-grey.
  Decided 2026-12-28: a caller may be asked before each frame is handed on whether it wants
  its samples (`Decoder::set_wanted`), as the VA-API decoders ask; a frame it passes over
  comes with its size and order and no samples, and isn't written out. The credits search
  measures one frame a second, and writing every frame was 13 % of its time on a 10-bit
  stream (`docs/benchmarks/2026-12-28-av1-cpu-loops.md`).
- **Damage:** a temporal unit whose OBUs or headers can't be read is dropped whole and
  counted, as `pieria-headers` reads a unit whole or not at all. A tile whose symbols run past
  its data is concealed whole, from the same place in the frame decoded before where that has
  the shape this one is decoded at and in mid-grey otherwise, and counted with its superblocks;
  the filters after the tiles then run over it as over any tile, so it isn't an exact copy.
  Past the frame's edges it is mid-grey, whatever its blocks left there before it was found
  damaged. A tile that
  stays within its data but doesn't end with the padding the specification asks for is kept
  as decoded and counted apart: an encoder may pad otherwise, and concealing its tiles would
  spoil good pictures. A reference frame the stream never held (lost, or before the frame
  decoding started at), or holds at a size or format a conformant stream couldn't predict
  from, predicts mid-grey and is counted.
- **Hostile input:** every frame's planes and grids are allocations within `Limits`, and a
  tile's contexts are made once a frame. A grid is held in bands of 64 rows, each its own
  allocation, so an 8K frame's fit the default limit on one allocation. Every loop is bounded by the frame's blocks or a
  fixed count: the symbol decoder gives zeros past the end of its data, a tile that reads far
  past it stops, and a Golomb code's prefix is read to 32 bits at most. Reads outside a plane,
  a grid or a table give a default and writes there do nothing, a CDF index past its array
  takes the array's last CDF, and a segment or level a conformant stream can't hold is
  clamped, so nothing reaches past what it was given. `unsafe` is denied outside the crate's
  `simd` module and its shared buffers (below). The `av1_cpu` fuzz target checks that nothing panics or hangs, that every
  frame is a whole picture of its size, and that decoding the same bytes twice gives the same
  frames; the `av1dec_threads` target checks that threads give what one thread does.
- **Checked against dav1d**, used as a black box, frame for frame and sample for sample.
  SVT-AV1 writes the encoder-made streams; it reaches most of the tools but not 128x128
  superblocks, monochrome, chroma palettes, loop filter deltas or film grain taken from a
  reference frame, among others. For those a test-only writer crafts streams (`src/craft.rs`): the decoder's own
  parsing runs over a writer that chooses each symbol at random and codes it, so a crafted
  frame holds whatever the syntax allows, with headers written from random settings. The
  crafting decoder reconstructs each frame as it chooses it, and a test checks that decoding
  the stream gives the same frames; dav1d decodes them as the reference. The writer is
  steered where the specification requires something of a conformant stream that random
  symbols wouldn't keep, as dav1d needn't agree on a stream that breaks it: a segment stays
  within the active ones; an intra block copy takes a vector that points at decoded samples
  of its tile, found by trying places, and is chosen only where there is one; a new vector
  stays near its prediction; frames keep within twice their reference frames' sizes. What it
  can't steer it detects, and leaves the stream out: transforms whose intermediate values
  leave their range (7.13.2) and vectors past the largest (6.10.25). Frames are compared
  with film grain and without it. Where dav1d was seen to depart from the specification
  (superres frames coded less than 16 samples wide, `docs/observations/av1-cpu-decoder.md`),
  the decoder keeps to the specification, the writer keeps away, and a unit test checks the
  process against its formula.
- **Speed before vector code** comes from the shape of the work, in safe Rust, and no sample
  may change by it, those of a damaged or non-conformant stream included.
  - The symbol decoder holds `SymbolValue` at the top of a 64-bit window over the
    complement of the data, and takes bytes as the window runs out, where the specification
    takes each bit as it is shifted in.
  - The levels of a transform block are kept two ways in one array of 16-bit entries, so
    that one pass over a coefficient's neighbours gives both of its contexts, and a
    coefficient is dequantized as its sign is read. The scans are held with all that follows
    from a coefficient's place, worked out when the crate is built: where it lies among the
    levels and in the block, and what the place adds to each context
    (`residual/scans.rs`).
  - The inverse transforms run on four rows or columns at once in 32 bits, or eight in 16
    bits where the block's coefficients sum to so little that no value of either pass can
    leave 16 bits: a value past them would be clamped where the specification's isn't. A
    test works out how much of each input any value of the working array holds. Rows and
    columns of zeros are left out, and a DC coefficient alone gives one value.
  - The transforms as the specification lists them stay in the tests: there every transform
    of every stream decoded runs both ways and must give the same samples.
  - The intra predictors work along the edges. The samples a row of a block takes from the
    edge above lie side by side there, a sample or two apart, so a row is one loop over them
    with the row's own weight or shift, where each sample asked for its place before; the
    edges are gathered a row and a column at a time. The predictors as the specification
    lists them, a sample at a time, stay in the tests, which compare the two on random edges
    for every block size, mode and angle, with and without upsampled edges
    (`docs/benchmarks/2026-12-24-av1-cpu-intra.md`).
  - The filters after the tiles go over the frame together, in steps of 64 luma rows and in
    place, in place of one whole frame after another: no copy of the frame is made, and its
    samples are still in the caches from one filter to the next. A step ends for each filter
    where the rows it reads are final (`decoder/filters.rs`): the loop filter at the step's
    end, CDEF and a restoration stripe 8 luma rows before it. What a filter changes and
    another still reads is kept: the two rows above a line of blocks for CDEF, the two rows
    either side of a stripe's end from before CDEF for loop restoration, and the three columns
    left of a block being restored. A frame with superres still takes a second picture, at
    its upscaled width. On one thread all of the frame's tiles are decoded, and the damaged ones
    concealed, before its first step.
  - Each of these filters works on whole rows, or on eight places of an edge at once, and is
    compared in the tests with the specification's listing.
  - A tile is read apart from being painted. Reading leaves its blocks on a tape (`tape.rs`):
    each block's modes, vectors, palettes and warp, and each transform block's place, type and
    levels, 16 bits each, which the painter dequantizes. A level of 15 or more that isn't its
    block's first doesn't fit, and few blocks have one: theirs are dequantized as they are read,
    a 32-bit word each. Painting (`painter.rs`) takes them off it in
    order and needs nothing else of the reader but the grid of blocks. Both still take turns
    after each superblock, so the tape holds one superblock, whose size bounds it. It is there
    for threads: a frame that starts from the CDFs of the frame before it, as nearly every
    frame does, has to wait until that one is read, and need not wait until it is painted.
  - The specification's arrays of what each 4x4 block is part of are one grid, and its places
    hold 8 bytes each: the transform sizes there, and the number of the block they are in, whose
    34 bytes are kept once, in a list (`plane/grid.rs`). A 1080p frame has 130,000 places and
    a few thousand blocks, so that is a quarter of the memory to write, read and clear, which
    several frames at once share a cache for. A tile's list goes to the frame's whole, the
    numbers in its places moved up by those before.
  - Predictions are held in 16 bits. A compound's two reach 36,955 at 10 bits before they are
    rounded, so 8,192 is taken from each and given back when they are blended. The
    interpolation filters work on whole rows. A direction whose motion is a whole number of
    samples isn't filtered: its filter would give the samples back. A block predicted from one
    reference that is so both ways, and has nothing blended in, is copied row by row. A block
    whose samples all lie within the reference is read where it is, and only one that reaches
    past an edge is copied, with the edge repeated.
  - Decided 2026-12-27: a compound whose two predictions are both the reference's samples as
    they are, weighing the same, is written as the mean of those samples, halves rounded up,
    straight from the two references: each prediction would be the samples times 16 less the
    bias, and their mean comes to that. A test compares it with the two predictions joined
    as 7.11.3.1 lists it.
  - Decided 2026-12-27: the motion field keeps one vector for an 8x8 block, the one projected
    there, and how far its own reference frame was. The specification's seven, one for each
    reference frame, are that vector scaled by a distance, and are worked out for the frame
    a block asks about: a frame's field is a seventh of the memory, written once
    (`docs/benchmarks/2026-12-27-av1-cpu-motion-and-neon.md`).
- **Vector code** (`src/simd`, under `simd.md`'s rules) is kept to the loops where a benchmark
  showed a gain over plain Rust (`docs/benchmarks/2026-12-23-av1-cpu-vector.md`): the CDEF
  filter in NEON and SSE4.1, and the interpolation filters and the two passes of the Wiener
  filter in SSE4.1. On aarch64 the compiler's own code for the last two was left as it is.
  Reading a symbol of four, as which nearly all of a coefficient's level comes, followed in
  both (`docs/benchmarks/2026-12-24-av1-cpu-coefficients.md`), and the inverse transforms in
  SSE4.1 (`docs/benchmarks/2026-12-24-av1-cpu-transforms.md`). So did the loop filter and
  the costs of CDEF's directions, and the CDEF filter of samples held in bytes has a kernel of
  its own (`docs/benchmarks/2026-12-24-av1-cpu-loop-filters.md`). The loop filter's lanes take
  a row's samples and give them back themselves, bytes widened and narrowed in the register
  where they went through an array of 16-bit numbers
  (`docs/benchmarks/2026-12-24-av1-cpu-edges.md`).
  Decided 2026-12-27: aarch64 has the interpolation filters, the CDEF filter of bytes, the
  costs of CDEF's directions and the loop filter's lanes in NEON as well, as each took less
  time than what the compiler made of its twin
  (`docs/benchmarks/2026-12-27-av1-cpu-motion-and-neon.md`). The Wiener filter's passes stay
  the compiler's there, where a NEON kernel was no faster, and so do the inverse transforms,
  which haven't been tried. A pass of the Wiener filter multiplies the two lines of a tap
  as one sum with SSE4.1; where two of its numbers don't fit 16 bits together, as after a
  pass across samples of 10 bits, it says what to take off one of them.
  Decided 2026-12-27, later (`docs/benchmarks/2026-12-27-av1-cpu-cdef-windows.md`): the
  transforms' two lane types are NEON registers on aarch64, as the compiler kept the plain
  ones in memory between the steps. CDEF copies the blocks that lie 64 samples across into
  one window, with the rows and samples around them, and the filters read that and write the
  plane: a copy for each block, and its result through an array, took a third of CDEF's
  instructions. Only the parts of a window that filtered blocks reach are copied, as a
  stream that filters few blocks otherwise copies more than it did. Luma blocks side by side
  that take the secondary taps of direction 0 alone, as all do where their 64x64 block chose
  no primary strength, are filtered sixteen samples of a row at a time, each difference
  between two samples worked out once for both. The costs of a direction's lines are
  weighed on x86-64 by two factors of 16 bits whose product is the weight. A frame handed
  on is written a register at a time on x86-64, whole cache lines of it past the caches
  (`simd.md`).
  Decided 2026-12-28 (`docs/benchmarks/2026-12-28-av1-cpu-loops.md`), after reading what
  the compiler made of the loops with the most samples on each machine:
  a pass of the Wiener filter on x86-64 takes the whole eights that all its seven lines
  have through one loop with one count, as asking each line at each eight took as long as
  the sums. The NEON interpolation of bytes takes them as signed, 128 less each, so that one
  widening multiply-add serves a tap of either sign: the compiler had made a product, its
  negation and a choice between them of a tap held without its sign. The steps of the
  transforms of 16 points and more are written out for each entry by a macro, so that an
  entry's angle, cosine and places are numbers in the code where a loop worked them out
  for every row or column; with debug assertions they stay loops, as an unoptimized build
  gives each copy its own part of the stack. And a block's residual is added to rows the
  plane gives in order.
  Decided 2026-12-29 (`docs/benchmarks/2026-12-29-av1-cpu-low-power.md`): on x86-64 CDEF's
  windows hold bytes less 128 (`simd::cdef::HELD`), as one subtraction of signed bytes gives
  a difference where unsigned ones take two; a strength whose taps would reach a difference
  held to 127 takes the twin, and no frame can have one. Blocks at the frame's edges are
  filtered as bytes too, with a mask of the samples that are there. The taps of every
  strength and direction are made once a frame. x86-64 asks for the rows of a block in a
  reference, and for those of the edges ahead, before it reads them (`simd/ahead.rs`).
  - Its `unsafe` is of two kinds: calling a function compiled for the instructions right after
    asking the processor for them, and loading or storing an array whose type gives its length.
    A store past the caches is one of the second kind, made where the array's place is a
    register's.
    A load of fewer numbers than a register holds copies them to an array first, in a
    function kept out of line: within the loading function the compiler made one call of the
    copy for whole registers too.
    No row of a plane is reached through a pointer. A symbol is too little to ask the
    processor for, so the loop over a block's levels is compiled as a whole for each kind of
    processor and asks once; what it reads symbols with is the value that only asking makes.
  - The steps of the transforms and of the loop filter are written once, over lanes of some
    type, and a block, or a line of edges, is worked on as a whole on lanes of plain Rust or of
    SSE4.1. A function of the lanes can't ask the processor itself, so calling the instructions
    there is a third place for `unsafe`: it is sound because every value of those types holds
    one that only asking the processor makes (`simd.md`). It has no size; making it part of the
    lanes costs 0.5 % of the time of long files on x86-64, and 1.3 to 1.7 % on intra frames
    alone.
  - Every sum fits its lanes, which the kernels rely on: CDEF's in 16 bits, as a strength is 60
    at most; the interpolation filters' from 8 bits in 16, with halved taps, as every tap is
    even; the transforms' in 16 where the sum of a block's coefficients is small enough, and in
    32 otherwise; the loop filter's in 16, as the taps of its widest sum to 16; the others in
    32. The CDEF filter of bytes adds up the samples each weight takes before weighing them:
    four at most, whose differences are held to 15 at 8 bits. A CDF's entries never reach 0 or
    32768, which the symbols' lanes rely on: no default does, and adapting moves an entry only
    part of the way. A neighbour outside the frame is held as 0xC000, whose difference from any
    sample gives nothing.
  - Each has a twin in plain Rust. The crate's tests and the `av1dec_simd` fuzz target compare
    the two, through a `twins` feature that only the fuzz target turns on.
- **Which tools the streams reach is counted,** in debug builds only: a test decodes the
  committed streams and fails if any tool goes unused.
- **A layout for the later stages.** A picture holds bytes at 8 bits and 16-bit numbers at
  10, for half the memory at 8 bits. What works on samples is written once, generic over the
  two (`plane.rs`, `Sample`), and which it is gets decided once a block or a frame, not once a
  sample. The edges of intra prediction, the predictions and what the filters keep are 16 bits
  at both depths. A finished frame is never written again and is shared by reference
  count; the frame being decoded has one writer. A tile owns its symbols, CDFs and contexts
  and writes only its own blocks of the frame, and its superblock rows are decoded in order
  with the prediction and reconstruction kernels apart from the parsing. A frame's motion
  field is worked out before its tiles and only read by them.
- **Frames on worker threads** (`decode_threaded`, `threads.md`). The calling thread reads the
  headers, keeps the reference slots and hands on the frames shown; the workers take three
  kinds of job (`decoder/queue.rs`):
  - **Reading a tile.** Any worker reads any tile, into a tape and grids of its own, which are
    then put together as one thread would have left them. The grids hold the tile's part of
    the frame alone: a frame may have 4,096 tiles. A frame's tiles are read once what
    they start from is there: the CDFs of the primary reference frame, which are kept as soon
    as the tile they come from is read, and the segments and motion vectors of other frames
    where it uses them. Up to three frames are read ahead of the next one to paint.
  - **Painting a frame,** a row of superblocks after another, with the filters following and
    each step's finished lines published. A block that predicts from another frame waits for
    the lines its vectors reach. One worker begins a frame and takes its rows in order, to the
    last; another with nothing to read takes the next row of the earliest frame that has one
    worth taking, before it begins a frame of its own, so a frame the others wait for is
    painted by all of them. A row is worth taking once the row above it is two superblocks
    ahead, which is what it waits for at each superblock: a block predicts from the samples
    above it and above to its right, and from nothing else outside its row. Each row is painted
    in a band of the frame that its worker alone holds; the last line of a band is handed to
    the band below a superblock at a time, as it is before the filters, in a buffer of its own.
    The filters run over the bands that are back, in order, by whichever worker ends a row
    they waited for, one at a time. A frame with intra block copy is painted by one worker, a
    tile after another, as its blocks may copy from any tile before their own.
  - **Adding film grain** to a frame to hand on, and writing it as NV12 or P010, at most three
    ahead of the calling thread.
  - Painting starts in decoding order, and a frame waits only for earlier ones, so the
    earliest never waits and no thread waits forever: every row of a frame has a worker, the
    one that began the frame if no other, and a row waits only for the row above it, taken
    before it, and for earlier frames. A job that fails or panics gives up
    every frame with the workers, which lets go whoever waits for one, and the decode ends
    with an error; a row that stops halfway lets go the rows below it. A frame painted
    meanwhile may have been predicted from one given up, so it isn't handed on: only frames
    finished before that are.
  - What the units led to waits in a queue in the stream's order: a frame's statistics are
    counted and its error given when its turn comes, so both are those of one thread, also
    where the sink fails or a later unit is refused. Every limit is checked before a frame is
    handed to the workers, so none refuses one later.
  - **Its `unsafe`** (`src/shared.rs`) is that of `h264-shared-planes.md` with two differences.
    The frame is painted and filtered in the shared buffer itself, not copied into it. A
    buffer's numbers past a count belong to its writer, as a slice of its own, which gives
    them up by raising the count; readers get a slice of those before it. The count goes up
    with release ordering after the numbers are written and is read with acquire ordering.
    And the writer's slice can be cut into parts, each a value that can't be copied and holds
    a range of the numbers no other holds: cutting divides one range in two, joining takes
    the part whose range follows and makes one of the two, and nothing else changes a range
    but giving up its first numbers. So two parts never reach the same number, whichever
    threads hold them, and the count stays at or before the start of every range: only the
    part whose range starts at the count raises it, and a part with no number left never
    stores it, so no two threads store it at once and it never goes back. The part that
    raises it reads it with acquire ordering first, so that whoever sees its count also sees
    what the parts before it wrote, whichever thread made that final. A row's band of the
    frame is such a part of each plane, and so is the line a band hands down. A part goes
    from the worker that painted it to the one that joins it through a lock, which orders the
    writes before the count that makes them final.
    One thread decodes into the same buffers, with nobody reading a frame before it is whole,
    and is the twin the tests and the fuzz target compare with. Miri runs the module's tests,
    and ThreadSanitizer the tests that decode on threads.
  - **Memory is bounded** by the frames with the workers, two more than the threads, and the
    eight reference slots. Each frame with the workers keeps the bytes of its unit; one read
    ahead has its grid of blocks and its tapes, and one being painted has its planes as well. Tapes
    take 256 MiB at most together, unless one frame alone needs more: a frame being read
    counts for the most its tiles' bytes could make of it. Up to five threads read two
    frames ahead of the next to paint, and more read three
    (`docs/benchmarks/2026-12-24-av1-cpu-memory.md`). A frame's grid goes once the frame is
    painted, and its tapes with it: its rows read them until then. Film grain is added to 32
    rows at a time, copied from the frame. Planes and bands are kept for reuse, at most 32 of
    each kind, and those of a size no longer used go first.
  - **The default count** is one more than the processors, at most 12, and 1 on one processor
    (`default_threads`). On four processors a fifth worker saved 1.5 % of the time and a
    sixth less than 1 %, for some 10 MB each; on sixteen, workers past the twelfth saved 2 %
    and took up to a quarter more memory (`docs/benchmarks/2026-12-24-av1-cpu-threads.md`).

Why: Much of what a video library gains today is AV1, and a server without a usable GPU has
only the processor to decode it with. Writing the decoder from the specification keeps
Pieria's code its own, as for H.264 and HEVC, and a decoder that is right before it is fast
gives the later stages something to be compared with bit for bit.

Date: 2026-12-24
