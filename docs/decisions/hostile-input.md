Decision: Every media file is treated as hostile. Code outside tests may not unwrap, expect,
panic or index without a check (workspace lints); sizes and offsets use checked arithmetic;
allocations, element counts, nesting depth and run time are capped by limits the host can
tighten. Every crate forbids unsafe code except the GPU and platform crates, which allow it one
block at a time with a SAFETY comment, and a crate's `simd` module, which may use it only to
call code compiled for instructions the processor was just found to have, under `simd.md`'s
rules. Two more modules may: `pieria-h264`'s shared planes, a picture's planes filled from the
top by one thread while others read the part filled (`h264-shared-planes.md`); and
`pieria-av1dec`'s shared buffers, for the same purpose (`av1-cpu-decoder.md`). `pieria-lock` is a
platform crate: its `linux/sys.rs` holds the calls that lock the command in (`locked-in.md`). Every
parser and decoder gets a fuzz target in the pull request that adds it. Pieria
writes only where the host tells it, never renames, moves or deletes an input, and refuses
copy-protected media instead of decrypting it.

Why: Media files are a common way to attack servers and players, and Pieria parses files from
anywhere.

Date: 2026-12-24
