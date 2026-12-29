Decision: A dependency's licence must let anyone use, change and ship it freely: MIT, MIT-0,
Apache-2.0, BSD-2-Clause, BSD-3-Clause, ISC, Zlib, 0BSD, CC0-1.0 or Unicode-3.0 (and NCSA, for
libFuzzer in the fuzz targets). Copyleft licences are refused, MPL-2.0 included, so symphonia,
UniFFI and cbindgen are not used: Pieria writes its own MP3 and AAC decoders, and its Swift
boundary is Rust `extern "C"` functions with a header its own build writes. `deny.toml` enforces
the list.

Code translated from another project's source counts as a dependency for this rule, and keeps its
notice in the file it went into (`crates/pieria-checks/tests/licence_notices.rs` checks both):

| Translated into | From | Licence |
|---|---|---|
| `crates/pieria-nvenc/src/ffi.rs` | NVIDIA's `nvEncodeAPI.h`, nv-codec-headers tag n12.1.14.1 | MIT, Copyright (c) 2010-2023 NVIDIA Corporation |
| `crates/pieria-vaapi/src/ffi.rs` and `ffi/` | libva's `va/va.h`, `va/drm/va_drm.h` and `va/va_dec_hevc.h`, intel/libva tag 2.24.1 | MIT, Copyright (c) 2007-2009, 2012 and 2014 Intel Corporation |
| `crates/pieria-gpu/src/vulkan/encoder/av1/ffi.rs` | The Khronos registry's `vulkan_core.h` and `vk_video/vulkan_video_codec_av1std_encode.h`, Vulkan-Headers tag `vulkan-sdk-1.4.370.0` | Apache-2.0 OR MIT, used under MIT, Copyright 2015-2026 The Khronos Group Inc. |
| `crates/pieria-gpu/src/vulkan/decoder/vp9/ffi.rs` | The Khronos registry's `vulkan_core.h`, `vk_video/vulkan_video_codec_vp9std.h` and `vk_video/vulkan_video_codec_vp9std_decode.h`, Vulkan-Headers tag `vulkan-sdk-1.4.370.0` | Apache-2.0 OR MIT, used under MIT, Copyright 2015-2026 The Khronos Group Inc. |
| `crates/pieria-gpu/src/vulkan/codec.rs` | The Khronos registry's `vulkan_core.h` (VP9 decoding's and AV1 encoding's profile and capability structures) | Apache-2.0 OR MIT, used under MIT, Copyright 2015-2026 The Khronos Group Inc. |

Decoders ported from their makers' own (`ported-decoders.md`) fill a crate each, which has the
licence beside it, in full, and names it in its manifest. Every file with ported code says so in its
first lines, and the check covers all three:

| Ported into | From | Licence |
|---|---|---|
| `crates/pieria-ape` | Monkey's Audio's SDK, version 13.74 | 3-clause BSD, Copyright 2000-2027 Matthew T. Ashland (`LICENSE-MONKEYS-AUDIO`) |
| `crates/pieria-mpc` | Musepack's decoder library, libmpcdec, of the source package r475 | 3-clause BSD, Copyright (c) 2005-2009, The Musepack Development Team (`LICENSE-MUSEPACK`) |

Data built into Pieria rather than code keeps its own licence and its text beside it:

| Built into | What | Licence |
|---|---|---|
| `crates/pieria-ass` (`fonts/NotoSans-Regular.ttf`) | Noto Sans Regular 2.015, the fallback font for burned-in subtitles (`fallback-font.md`) | SIL Open Font License 1.1, Copyright 2022 The Noto Project Authors (`fonts/OFL.txt`) |

A crate that builds such data in names its licence beside its own (`pieria-ass`:
`GPL-3.0-or-later AND OFL-1.1`), and `pieria licences` prints the notice.

`pieria licences` also prints the notices of the crates linked into the program, of Rust's standard
library and what that links, and of the headers and ported decoders above. `release/notices.py` collects them from the
files the crates came with into `crates/pieria-cli/src/licences/`; the check fails while they aren't
those of `Cargo.lock`. Where a crate offers several licences, MIT is taken if it's among them, as
its notice is short. Crates that only run at build time (procedural macros and what they use) are
listed apart and need no notice, not being in the program. A crate that came without its licence's
text, or whose text names no one, is listed with the authors its manifest gives.

Why: Permissive code puts no conditions on Pieria's own licence or on its App Store permission,
which only works if every dependency allows it. MIT, the BSD licences and ISC ask that a program
built from such code comes with their notices, so a released program has to carry them itself.

Date: 2026-12-10
