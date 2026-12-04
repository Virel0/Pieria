Decision: Releases are tagged versions built by CI, with SHA-256 sums and GitHub artifact
attestations. Melete pins a release by version and checksum, as it does its ffmpeg today.

Why: Melete runs Pieria on every file it plays, so it must be able to tell exactly which build
it is running and that the build came from this repository.

Date: 2026-12-04
