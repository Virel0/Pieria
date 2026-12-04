Decision: A dependency's licence must let anyone use, change and ship it freely: MIT, MIT-0,
Apache-2.0, BSD-2-Clause, BSD-3-Clause, ISC, Zlib, 0BSD, CC0-1.0 or Unicode-3.0 (and NCSA, for
libFuzzer in the fuzz targets). Copyleft licences are refused, MPL-2.0 included, so symphonia,
UniFFI and cbindgen are not used: Pieria writes its own MP3 and AAC decoders, and its Swift
boundary is Rust `extern "C"` functions with a header its own build writes. `deny.toml` enforces
the list.

Why: Permissive code puts no conditions on Pieria's own licence or on its App Store permission,
which only works if every dependency allows it.

Date: 2026-12-04
