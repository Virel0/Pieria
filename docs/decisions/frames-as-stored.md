Decision: The container readers hand out frames and timestamps as the file stores them. Matroska's
frame timestamps are the cluster's plus the block's, before a track's codec delay is taken off;
MP4's sample times are before the edit list. Reading the first frames of a file looks no further
than 32 MiB past where the media starts (Matroska's first cluster, a transport stream's start),
so a track with no early frames costs a bounded read, not the whole file.

Jobs that copy a whole file, or the rest of it from a keyframe, walk every frame instead:
`pieria_mkv::each_frame` from a cluster's position, `pieria_mp4::each_sample` from a byte of the
file. Both hand frames to a callback one at a time, in the order the file stores them, so a
film is never held in memory, and the callback can stop the walk. Matroska's laced frames come
one after another with their block's timestamp; a BlockGroup's BlockDuration comes with its
frames, as subtitles need. Matroska frames come with header stripping and zlib compression
undone; tracks compressed with bzip2 or LZO, or encrypted, are refused, as copying them would
give wrong bytes. MP4 samples come with their
duration from the time table, the last one's up to the track's end. QuickTime's uncompressed
sound has a sample per audio frame in its tables, and each comes on its own; ffmpeg groups them
into packets.

Why: What to subtract, and when, belongs to whoever plays or reports the frames; a reader that
applied it would hide what's in the file and could apply it twice. The bound keeps a probe of a
film fast when one of its tracks (a subtitle, a commentary) starts late. A remux reads every
frame anyway; handing them out one by one keeps its memory to one frame's size.

Date: 2026-12-05
