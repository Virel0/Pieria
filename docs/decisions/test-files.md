Decision: Small test files made by Pieria's own scripts are committed (ffmpeg may make them, run
as a black box). Larger public sets, such as the Matroska and FLAC test files, conformance
streams and AV1's Argon streams, are fetched by a script into an ignored folder, each pinned by
SHA-256. FFmpeg's FATE samples are never committed, as they carry no licence. No file from a
real library is ever used.

Why: Tests need real media, but the repository has to stay small, legally clean and free of
anyone's personal files.

Date: 2026-12-04
