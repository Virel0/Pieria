Decision: The decoders for Monkey's Audio and Musepack are ported from the ones their makers
publish under the 3-clause BSD licence. This is an exception to writing every format from its
specification (`written-from-specifications.md`), for these two formats only, and only from these
files:

- **Monkey's Audio**: the maker's own files that decoding needs under `Source/` of its SDK,
  version 13.74. Its "3rd Party" folder isn't read.
- **Musepack**: `libmpcdec` and the BSD-licensed headers in `include/mpc` of the source package
  `musepack_src_r475`. The rest of that package is under the LGPL or names no licence, and isn't
  read. It may be built and run, to make test files and to compare with.

What is ported is written as Pieria's own code is: the same structure, limits, checks and tests,
in safe Rust, not a line-by-line translation. The makers' sources aren't in the repository. Each
crate has the licence it was ported under beside it, names it in its manifest (`GPL-3.0-or-later AND
BSD-3-Clause`), and says so at the top of every file with ported code. `pieria licences` prints the
notice (`dependency-licences.md`).

FFmpeg's decoders of both formats are still only run, never read.

Why: Neither format has a full public specification, and music libraries hold both. Learning a
format from files alone, as `alac-and-wavpack-sources.md` does, needs an encoder that shows every
part of it. Here the encoders at hand don't write the older versions, so files in them would fail
in ways no test could show. The licence allows the port and asks only for its notice, which the
program already prints for the libraries it's built with.

Date: 2026-12-29
