Decision: A dependency may be an independently written Rust crate, or a Rust port of a modern C
library that isn't FFmpeg (rav1d from dav1d, ebur128 from libebur128, the libopus ports). Where
such a crate exists with a permitted licence and passes vetting, Pieria uses it; otherwise
Pieria writes the piece itself. Vetting covers the licence, upkeep (owners, last release),
telemetry, what it reads or sends, and its use of unsafe code. Dependencies are pinned with `=`,
`Cargo.lock` is committed, and each new one is explained in its pull request. Never used:
anything derived from FFmpeg, OxideAV (it ships Blu-ray decryption), leaked Dolby, Blu-ray or
DVD documents.

Why: Rewriting what already exists under the right terms wastes effort, while code of unclear
origin or licence puts the whole engine at risk.

Date: 2026-12-04
