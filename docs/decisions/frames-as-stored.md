Decision: The container readers hand out frames and timestamps as the file stores them. Matroska's
frame timestamps are the cluster's plus the block's, before a track's codec delay is taken off;
MP4's sample times are before the edit list. Reading the first frames of a file looks no further
than 32 MiB past where the media starts (Matroska's first cluster, a transport stream's start),
so a track with no early frames costs a bounded read, not the whole file.

Why: What to subtract, and when, belongs to whoever plays or reports the frames; a reader that
applied it would hide what's in the file and could apply it twice. The bound keeps a probe of a
film fast when one of its tracks (a subtitle, a commentary) starts late.

Date: 2026-12-04
