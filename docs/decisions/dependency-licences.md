Decision: A dependency's licence must let anyone use, change and ship it freely: MIT, MIT-0,
Apache-2.0, BSD-2-Clause, BSD-3-Clause, ISC, Zlib, 0BSD, CC0-1.0 or Unicode-3.0 (and NCSA, for
libFuzzer in the fuzz targets). Copyleft licences are refused, MPL-2.0 included, so symphonia,
UniFFI and cbindgen are not used: Pieria writes its own MP3 and AAC decoders, and its Swift
boundary is Rust `extern "C"` functions with a header its own build writes. `deny.toml` enforces
the list.

Code translated from another project's source counts as a dependency for this rule, and keeps its
notice in the file it went into:

| Translated into | From | Licence |
|---|---|---|
| `crates/pieria-nvenc/src/ffi.rs` | NVIDIA's `nvEncodeAPI.h`, nv-codec-headers tag n12.1.14.1 | MIT, Copyright (c) 2010-2023 NVIDIA Corporation |
| `crates/pieria-vaapi/src/ffi.rs` | libva's `va/va.h` and `va/drm/va_drm.h`, intel/libva tag 2.24.1 | MIT, Copyright (c) 2007-2009 and 2012 Intel Corporation |

Why: Permissive code puts no conditions on Pieria's own licence or on its App Store permission,
which only works if every dependency allows it.

Date: 2026-12-10
