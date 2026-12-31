Decision: A crate may use vector instructions (SIMD) and other instructions the compiler won't
reach by itself, such as carry-less multiplication, where a benchmark against the scalar code
shows a gain, and only under these rules:

- **One module per crate,** named `simd`, with a file per architecture (x86-64, aarch64). The
  crate's `#![forbid(unsafe_code)]` becomes `#![deny(unsafe_code)]`, with `#[allow(unsafe_code)]`
  on that module alone.
- **A scalar twin** for each function: the plain Rust code that does the same work, which every
  other processor runs and which the module's tests compare with on every input they try, bit
  for bit for integer code, within a tolerance stated beside the test for float code.
- **A differential fuzz target** that runs both on any bytes and asserts they agree.
- **Checked at run time:** an instruction set is used only after `is_x86_feature_detected!` or
  `is_aarch64_feature_detected!` says the processor has it, even the ones every processor of
  the architecture has (SSE2, NEON), so the rule has no exceptions to remember. Anything else
  falls back to the twin.
- **`unsafe` only to call** a function compiled for the instructions (`#[target_feature]`) right
  after that check, or to load from a slice whose length was just checked, each block with a
  `// SAFETY:` comment saying why it holds. The functions take slices and integers, never
  pointers, so the rest is checked Rust.
- **Or where a value proves the check:** Decided 2026-12-24: code written once over a trait and
  run on vector lanes or on plain arrays (`pieria-av1dec`'s transforms, loop filter and symbol
  reader) calls the instructions from the trait's functions, which can't be `#[target_feature]`
  functions themselves and aren't right after the check. Such a function may call one in an
  `unsafe` block if it holds a value that proves the check was made: a type of no size, one for
  each instruction set, whose field is private to a small module where only the function that
  asks the processor makes one (`simd::x86::Sse41::ask`). Whatever makes lanes from anything
  else takes that value, and every value of lanes holds one, so lanes can't exist where the
  instructions don't: they have no `Default`, and a function given a slice of lanes returns
  before the call if it is empty. The `// SAFETY:` comment names the value.
- **Rows of a plane in place, through one checked type:** Decided 2026-12-18: a kernel that
  changes samples where they lie, as a deblocking edge whose lines are rows of a plane, may read
  and write those rows through a small type that borrows the slice, checks once that every row
  it will reach lies within it, and is the only code that reads or writes plane rows in place
  through a pointer (`pieria-h264`'s `simd::window`). The vector functions take that type,
  slices and integers, never pointers; its tests run under Miri, and the kernel's twin does the
  same work by indexing the slice.
- **The same type for reading and for plain writes:** Decided 2026-12-19: the checked type of
  the bullet above may also borrow a plane it only reads (`Window::over`, a shared borrow, so no
  writing window or `&mut` can exist beside it), as a block copied or predicted from a reference
  picture reads that picture's rows; and code without vector instructions may write a block's
  rows through it (`simd::block`), where that saves a bounds check a row. The check is the same
  one; it stays the only code that reads or writes plane rows through a pointer; the vector
  kernels that use it have twins that index the slice, and its tests run under Miri wherever
  Miri runs the instructions.
  Decided 2026-12-30: `pieria-av1enc`'s kernels read a block's rows through such a type as
  well (`simd::held`), and only read: a search's sums of a block ran to its last row nearly
  every time, and finding and bounding each row cost more than summing it
  (`docs/benchmarks/2026-12-30-av1-kernels.md`). It checks once that the slice holds every
  row, gives the last row for a number past it, and its tests run under Miri.
- **One kernel for several instruction sets:** Decided 2026-12-24: kernels whose arithmetic is
  the same everywhere may be written once over a short list of instructions that a file per
  architecture gives the same names (`pieria-h264`'s `simd::deep`, for samples above 8 bits).
  Each kernel and each named instruction is a `#[target_feature]` function for whichever set
  the build has, called after the usual check, with a twin as any other.
- **Asking for memory ahead of time:** Decided 2026-12-29: x86-64's `_mm_prefetch` may be called on
  a sample a slice holds, taken by reference, where a benchmark shows a gain
  (`docs/benchmarks/2026-12-29-av1-cpu-low-power.md`). Every x86-64
  processor has it, so it isn't asked for. It reads nothing the program sees, so it has no twin,
  and Miri, which doesn't run it, leaves it out.
- **Stores past the caches:** Decided 2026-12-23: samples written once and not read soon after,
  as a finished picture's, may be stored with x86-64's non-temporal instructions where a
  benchmark at the default threads shows a gain. Rust's memory model doesn't cover such stores
  until a fence, so the safe function that makes them ends with `_mm_sfence`, whatever way it
  returns, before anything else can read what it wrote. They need an aligned place: one that
  isn't gets an ordinary store. Miri runs neither instruction, so under Miri the function
  makes ordinary stores to the same places and no fence. The gain comes from memory bandwidth, and a
  processor with a large last cache may see none.
  Decided 2026-12-26: rows copied to a picture that other threads take references from are such
  samples too, though they are read soon after, where the benchmark still shows the gain
  (`docs/benchmarks/2026-12-26-h264-cpu-ten-bits-speed.md`): most of a picture is not read
  before a small processor's caches would have dropped it. There the fence also comes before
  the store that says the rows are there, so a thread that sees them counted sees them whole.
  H.264's rows are no longer copied, so it has no such stores since later that day
  (`h264-shared-planes.md`).
  Decided 2026-12-29: VP9's frames handed on as NV12 or P010 are written so as well, as AV1's
  are (`docs/benchmarks/2026-12-29-vp9-cpu-low-power.md`).
  Decided 2026-12-29: so are MPEG-4 Part 2's frames of 2^20 luma samples or more, which later
  pictures are predicted from, eight macroblocks at a time with a fence for each plane, all before
  their row is said to be there (`docs/benchmarks/2026-12-29-mpeg4-part2-low-power.md`).
  Decided 2026-12-26, for HEVC's finished pictures (`docs/benchmarks/2026-12-26-hevc-cpu-films.md`):
  one fence for a block of lines, not one a line, as a fence waits for every store before it;
  only whole 64-byte cache lines are stored this way, since one stored in part goes to memory
  in parts; and a picture's samples begin at a multiple of 64 bytes, so that the blocks it is
  written in are whole cache lines.
  Decided 2026-12-27: the frames `pieria-av1dec` hands on are written so too, the whole cache
  lines of each row, with a fence for the luma and one for the chroma
  (`docs/benchmarks/2026-12-27-av1-cpu-cdef-windows.md`).
- **The twin compiled twice:** where the gain is the compiler's own vectorizing with wider
  registers, the function for the instructions may be the twin itself, inlined into a
  `#[target_feature]` function. The compiler neither reorders floating-point arithmetic nor
  fuses a multiplication with an addition unless asked, so such code gives the twin's bits
  exactly, floats included, and its tests and fuzz target compare them so; FMA, which would
  change them, is not enabled for it. Which NaN an operation on two NaNs gives depends on the
  order of its operands, which the compiler may swap between the two builds. Decided 2026-12-08
  (owner): any NaN equals any NaN; every other value bit for bit.
- **Fused multiply-add within a stated tolerance:** Decided 2026-12-08 (owner): FMA for
  Vorbis and Opus, within a stated tolerance. Where fusing each multiplication with the
  addition it feeds (`f32::mul_add`, one rounding instead of two) speeds up a float decoder,
  its code may be compiled a second time asking for that, for FMA (with AVX2 on x86-64; on
  aarch64, where every processor has it but the compiler doesn't fuse unless asked, only where
  that measures a gain). The fused code then differs from the twin by rounding, so its tests
  and fuzz target compare the two within a tolerance stated beside them, worked out from the
  arithmetic and the measured difference. The codec's existing test bounds hold unchanged, and
  its output stays as close to ffmpeg's as the twin's, both measured and recorded in
  `docs/benchmarks/`. The twin keeps the bits it had. Measured and kept for Opus's CELT
  synthesis and spreading rotation; measured and dropped for Vorbis and AAC, whose shared
  inverse MDCT gained nothing from FMA over the same code with AVX2 alone
  (`docs/benchmarks/2026-12-08-opus-fma.md`).
- **Plain code compiled a second time, exact:** Decided 2026-12-31: where a step is plain
  Rust on rows of values that the compiler makes of registers, and wider registers would
  hold more of them, its functions may be written once in a macro and compiled twice:
  plainly, and under `#[target_feature]` for the wider set (`pieria-av1enc`'s
  transforms of the live preset, for AVX2). The second copy lives beside the first, outside the
  `simd` module, since it has no `unsafe` in it; the one `unsafe` call into it is in
  `simd`, after the usual check. The plain copy is its twin: the two do the same
  operations on each value in the same order, nothing is fused, so they agree bit for
  bit, floats included, and a test and the fuzz target hold them to that.
- **Or a closure compiled again:** Decided 2026-12-31: `pieria-av1enc`'s `simd::wider` runs a
  closure inside a function compiled for AVX2, after the usual check, so that loops of plain
  integer Rust needn't be written in a macro. The closure and all it calls are
  `#[inline(always)]`, without which they would be compiled plainly: that costs the gain, never
  the result. The code is its own twin, the same source compiled plainly wherever the
  processor lacks AVX2.
- **Exact where the scalar code is:** integer code gives the same numbers as its twin, which
  may need conditions (sums known to fit their lanes); those are worked out, documented, and
  tested at their edges.

Why: Some of the work Pieria takes over from ffmpeg is bound by arithmetic the compiler won't
vectorize, such as FLAC's frame CRC and the 64-bit sums of 24-bit linear prediction, and the
speed rule (`speed-and-memory.md`) asks Pieria to match ffmpeg there. Keeping the instructions
in one module beside a twin, checking the processor first and fuzzing the two against each other
keeps the `unsafe` small, reviewed and tested, as hostile input demands.

Date: 2026-12-05
