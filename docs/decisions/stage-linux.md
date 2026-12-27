Decision: Stage a trusted Linux CLI with Python 3.11 or later on its
native runner. After a locked release build from the reviewed tag, use

    python3 release/stage.py target/release/pieria "$GITHUB_REF_NAME" x86_64 staged
    python3 -B release/test_stage.py

Use aarch64 on the ARM64 runner. The directory must be new. The expected
tag is v followed by the three numeric workspace version components.
The script checks the executable's ELF architecture, its reported
version and its embedded notices. It runs the executable to read these.
Use only the runner's own trusted output in an isolated build directory.

Each archive contains pieria, LICENSE, LICENSE-EXCEPTION and NOTICES.
The separate SHA256SUMS covers both the archive and the executable inside.
Use a separate directory per architecture and keep the matching manifest
with it. Check both digests before pinning that executable in a host image.
Discard the staging directory on any failure.

Why: Fixed names, ownership, modes and timestamps avoid leaking builder
paths and make packaging repeatable for identical inputs on the same
toolchain. Matching digests do not prove origin. The release job still
has to verify the tag, attest the exact package and manifest and make
corresponding source available as part of the existing release policy.
This step never creates a tag, publishes a release or installs a binary.

Date: 2026-12-26
