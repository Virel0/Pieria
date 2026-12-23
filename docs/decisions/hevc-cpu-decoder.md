Decision: Pieria decodes HEVC on the processor in its own crate, `pieria-hevc`, written from
ITU-T H.265's free 01/2026 edition, with no other decoder's or encoder's code read, so servers
with no usable GPU can transcode it. It reuses `pieria-headers` for everything before the slice
data: parameter sets, slice segment headers, picture order counts, reference picture sets and
lists, and the decoded picture buffer (`hevc-headers.md`, `hevc-dpb.md`). This first stage
decodes on one thread in safe Rust and aims at being right; threads, vector code and the
command line come after it.

- **Scope:** the Main and Main 10 profiles, 4:2:0 at 8 or 10 bits: CABAC and all of the slice
  data syntax; coding tree blocks of 16 to 64 samples; every intra mode with reference sample
  substitution, smoothing (the strong filter too) and constrained intra prediction; merge mode
  with spatial, temporal, combined and zero candidates, and the parallel merge level; AMVP with
  scaled spatial and temporal candidates; luma and chroma interpolation with reference samples
  outside the picture; default and explicit weighted prediction; transforms of 4 to 32 samples,
  the DST, transform skip, lossless coding units, scaling lists, sign data hiding,
  `cu_qp_delta` and chroma QP offsets; PCM; asymmetric partitions; the deblocking filter and
  sample adaptive offset; several slices and dependent slice segments a picture; tiles;
  wavefronts, their substreams decoded in order; and the pictures H.265 leaves out where
  decoding starts, as `pieria-headers` finds them.
- **Refused as unsupported** (`Error::Unsupported`), as the first picture needing it begins:
  chroma formats other than 4:2:0, bit depths other than 8 and 10 (and luma's unlike
  chroma's), the range extensions' tools, and tiles together with wavefronts, which the Main
  profiles don't allow (A.3.2) and which no reference at hand decodes alike. Other layers than
  the base layer are passed over.
- **Output** has the shape the GPU decoders hand on: each picture cropped to its conformance
  window, as NV12 at 8 bits and as P010 at 10 (each sample two bytes, little endian, in the top
  ten bits), in output order through the decoded picture buffer's bumping, with its picture
  order count and the tag of the unit its first slice segment came in (`Decoder::set_tag`).
- **Damage:** slice data that breaks a rule stops its slice segment, as does a segment reaching
  a coding tree block another one decoded; dependent segments after it wait for the next
  independent one. Every block no segment decoded is copied from the same place in the last
  picture decoded (mid-grey without one) and counted. A reference picture that isn't there (a
  stream starting mid-way, a lost picture) is stood for by a mid-grey picture, as H.265 makes
  up the pictures a CRA picture's leading pictures would need (8.3.3), and counted.
- **Hostile input:** every picture's planes and grids are allocations within `Limits`, as is
  the layout of its tiles; a picture keeps at most one slice for each coding tree block. Every
  loop is bounded by the picture's blocks or a fixed count, the arithmetic decoder gives zeros
  past the end of its data and the segment stops at the next coding tree unit, and levels,
  Exp-Golomb suffixes and QP differences past what a conformant stream holds are clamped or
  end the segment, so nothing overflows. There is no `unsafe`: the crate forbids it. The
  `hevc_cpu` fuzz target checks that nothing panics or hangs, that every frame is a whole
  picture of its size, and that decoding the same bytes twice gives the same frames.
- **Tables** were written from the specification's: the arithmetic decoder's range and
  transition tables and the transform matrix were extracted from its text by a script, the
  matrix checked against the cosine symmetry its 32 first-column values imply, and the context
  initialisation values checked against the same text value by value. One mistake got through
  to the first comparison with ffmpeg: `coded_sub_block_flag`'s four initial values were left
  out, so every 8x8 block desynchronised.
- **Checked against ffmpeg and two other references.** Every frame of 77 x265 streams (1791
  frames: several sources, presets from ultrafast to veryslow, 8 and 10 bits, sizes from 64x64 to
  1280x720, the options that switch each tool on and off) was compared with ffmpeg's decoder:
  74 streams are the same bit for bit, and 3 differ in 155 bytes, where lossless coding units
  meet sample adaptive offset and ffmpeg alone differs from x265's own reconstruction and from
  a hardware decoder (`docs/observations/hevc-ffmpeg-loop-filters.md`). No encoder at hand
  writes tiles, dependent slice segments or PCM, so a test-only writer crafts intra streams
  that hold them from random syntax elements (`src/craft.rs`); what ffmpeg decodes of those
  the same way and what it doesn't is in the same note.
- **Random streams of I, P and B pictures** (`src/craft/random.rs`, tests only) reach what
  neither x265 nor that writer does: long-term reference pictures, four prediction blocks in
  an inter coding unit, parallel merge levels above the least, and inter pictures in tiles,
  wavefronts and dependent slice segments. Inter syntax hangs on so much of what was decoded
  before that a second model of it would be a second decoder. Instead the decoder's own parser
  writes the slice data: in tests, a picker can stand where the arithmetic decoder is, draw
  each bin the parser asks for at random, and code it with the arithmetic encoder. What comes
  out is a stream any decoder can read, whose parameter sets and headers are drawn from what the
  profiles allow. A mistake in the parser would be written into the stream with it, so these
  streams prove nothing by themselves: ffmpeg's decoder is what they are compared with.
- **Which tools the streams reach is counted,** in debug builds only: a test decodes the eleven
  committed streams and fails if any of 70 tools and cases goes unused.
- **Bytes at 8 bits, 16-bit words at 10.** A plane holds one or the other, and what works on
  samples is generic over the two, compiled for each. A stage's code is still written once;
  bytes halve what the caches have to hold and double what a vector does.
- **A row of coding tree blocks at a time.** Once a row and those above it are decoded, the
  deblocking filter runs on it, then sample adaptive offset on the lines no later edge
  changes, which writes them to the finished picture (`src/rows.rs`). The picture being
  decoded holds only the lines still needed, about two rows, and no picture is copied for the
  offset filter to compare with. The last line of each row is kept as it was before deblocking,
  because intra prediction in the next row reads it so. The samples are those of filtering the
  whole picture at once, whatever order its slices and tiles come in.
- **Buffers go round.** A picture nobody holds any more gives its planes and motion to a
  later one. What a picture reads before writing is cleared: its motion is, because a damaged
  picture's blocks may never be decoded and later pictures read their motion, which would
  otherwise be another picture's.
- **The arithmetic decoder** is `pieria-h264`'s engine, one 64-bit register with the offset at
  a fixed place and no branch on a context-coded bin, copied into locals while a block's levels
  are read. It gives up on damaged data at the bin the first stage's engine did, so that damaged
  streams keep their samples: how many words had been read depended on the kind of bin that
  took a word's last bit, and the engine notes that. A test compares it with that first engine,
  bin by bin and past the end of the data.
- **Levels are scaled as they are read** and kept in 16 bits. A transform runs only over the
  columns and lines that hold a level, in 32-bit sums, and a block with a first level alone is
  filled with one value.
- **Loops the compiler can turn into vectors.** What runs on samples works in 16 bits wherever
  its sums fit, takes blocks in strips whose width is known when the code is compiled, and has
  a copy of each transform stage for each size. That is plain Rust; vector code by hand is
  weighed against it, not against a loop of single samples.
- **Vector code by hand only on x86-64,** in `src/simd.rs` (`simd.md`): SSE4.1 for the
  interpolation filters and for the inverse DCT's stages of 8 samples and more, whose sums of
  products the compiler doesn't turn into the instructions for them. Everywhere else, and for
  all of it on aarch64, what the compiler makes of the plain Rust was as fast
  (`docs/benchmarks/2026-12-23-hevc-cpu-sse41.md`).
- **A layout for the later stages.** A finished picture is never written again and is shared by
  reference count; the picture being decoded is owned by one decoder. The later stages change
  this where threads need it: rows handed to other threads as they are filtered, planes shared
  while they fill as `pieria-h264` shares them (`h264-shared-planes.md`).
- **Speed is not yet what the speed rule asks** (`speed-and-memory.md`): a first timing on one
  thread is in `docs/benchmarks/2026-12-23-hevc-cpu-first.md`, and one after the changes to how
  the decoder works in `docs/benchmarks/2026-12-23-hevc-cpu-one-thread.md`. Until threads close
  that gap, and the command line is wired to it, no job is taken over from ffmpeg.

Why: Many of the files a video library holds are HEVC, and a server without a usable GPU has
only the processor to decode them with. Writing the decoder from the specification keeps
Pieria's code its own, as for H.264, and a decoder that is right before it is fast gives the
later stages something to be compared with bit for bit.

Date: 2026-12-23
