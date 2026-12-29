Decision: Pieria's own code is written from the published specifications of each format (RFCs,
ITU, ETSI, W3C, the AV1 and VP9 specifications, Apple's QuickTime format). It is never derived
from FFmpeg's code. ffmpeg and ffprobe may be run as black boxes, to make test files and to
compare results, but their source isn't read while writing Pieria. Monkey's Audio and Musepack,
which have no full specification, are the one exception (`ported-decoders.md`).

Why: FFmpeg is good code but old code. Pieria is meant to be modern code of its own, shaped for
the apps that use it, and free of any question of being a derivative of FFmpeg.

Date: 2026-12-04
