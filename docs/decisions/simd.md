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
- **The twin compiled twice:** where the gain is the compiler's own vectorizing with wider
  registers, the function for the instructions may be the twin itself, inlined into a
  `#[target_feature]` function. The compiler neither reorders floating-point arithmetic nor
  fuses a multiplication with an addition unless asked, so such code gives the twin's bits
  exactly, floats included, and its tests and fuzz target compare them so; FMA, which would
  change them, is not enabled for it. Which NaN an operation on two NaNs gives depends on the
  order of its operands, which the compiler may swap between the two builds. Decided 2026-12-08
  (owner): any NaN equals any NaN; every other value bit for bit.
- **Exact where the scalar code is:** integer code gives the same numbers as its twin, which
  may need conditions (sums known to fit their lanes); those are worked out, documented, and
  tested at their edges.

Why: Some of the work Pieria takes over from ffmpeg is bound by arithmetic the compiler won't
vectorize, such as FLAC's frame CRC and the 64-bit sums of 24-bit linear prediction, and the
speed rule (`speed-and-memory.md`) asks Pieria to match ffmpeg there. Keeping the instructions
in one module beside a twin, checking the processor first and fuzzing the two against each other
keeps the `unsafe` small, reviewed and tested, as hostile input demands.

Date: 2026-12-05
