Decision: Pieria's description of a file uses its own versioned types, not ffprobe's JSON. The
types live in `pieria-probe`, so Melete can use them directly; the command-line tool prints the
same types as JSON.

Why: Copying ffprobe's shape would tie Pieria to FFmpeg's names for good, while shared types let
the server and the apps agree on one description of every file.

Date: 2026-12-04
