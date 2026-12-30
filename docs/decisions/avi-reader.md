Decision: Pieria reads AVI files, without writing them, with its own code in a crate of its own,
`pieria-avi`, written from Microsoft's AVI RIFF File Reference and its pages on the structures it
names, and from the OpenDML AVI File Format Extensions 1.02:

- https://learn.microsoft.com/en-us/windows/win32/directshow/avi-riff-file-reference
- https://learn.microsoft.com/en-us/previous-versions/windows/desktop/api/aviriff/ns-aviriff-avimainheader
- https://learn.microsoft.com/en-us/previous-versions/windows/desktop/api/aviriff/ns-aviriff-avistreamheader
- https://learn.microsoft.com/en-us/previous-versions/windows/desktop/api/aviriff/ns-aviriff-avioldindex
- https://learn.microsoft.com/en-us/previous-versions/windows/desktop/api/aviriff/ns-aviriff-avisuperindex
- https://learn.microsoft.com/en-us/previous-versions/windows/desktop/api/aviriff/ns-aviriff-avistdindex
- https://learn.microsoft.com/en-us/windows/win32/api/wingdi/ns-wingdi-bitmapinfoheader
- https://learn.microsoft.com/en-us/windows/win32/api/mmreg/ns-mmreg-waveformatex
- https://learn.microsoft.com/en-us/windows/win32/api/mmreg/ns-mmreg-waveformatextensible
- OpenDML AVI File Format Extensions, version 1.02 (OpenDML AVI M-JPEG File Format
  Subcommittee, 1996), as published at http://www.jmcgowan.com/odmlff2.pdf

What these documents name without a value (the keyframe flag of `idx1`), the codes that name
each codec, and how ffmpeg times chunks the documents leave open, were learned from files ffmpeg
wrote and ffprobe's reading of them, recorded in `docs/observations/avi.md`. No other program's
AVI code was read.

The reader walks the first RIFF part (`AVI `) and every OpenDML continuation (`AVIX`) after it,
reads the header list whole within the limits, and notes each part's `movi` list. A stream's
data chunks come from OpenDML's indexes when every stream has one (a super index's standard
indexes, or a standard index in the header), else from `idx1`, whose offsets count from the
first `movi` list's type or, where its first entry says so, from the file's start, with any
later parts walked; else from a walk of the `movi` lists, `rec ` lists included. An index that
points at nothing in the file, or lists no chunk at all, is passed over for the next, and so are
super indexes that point at one standard index twice or at two that overlap. Decided 2026-12-25: so
is one that is wrong in part. Nine entries of each stream, spread from its first to its last, must
give the place and size of a chunk of that stream, no chunk may follow the last one listed, and a
stream whose header gives it a length must have some.
Such an index is kept after all where the walk finds fewer chunks than it lists. The entries of all
streams together stay within the limits' element count. The walk steps past damaged data, a
code no `movi` list holds, to the next video or audio chunk of one of the file's streams within
the next MiB. Chunks whose data the file no longer
holds whole are left out. Palette changes (`##pc`) are skipped. Where the index doesn't mark
keyframes, they're told from the data: H.264 by an IDR slice or recovery point, MPEG-4 Part 2
by its first frame's coding type, every Motion JPEG and uncompressed frame, every chunk of a
stream that isn't video; other video gives none.

Times are in each stream's ticks of `dwScale / dwRate` seconds, from its `dwStart`. An audio
stream with a sample size counts samples by its chunks' bytes; any other counts a sample per
chunk, video a frame per chunk whatever its sample size says, an empty video chunk being a
frame repeated, an empty audio chunk taking no time. Chunks are read
in the file's order, each stream's in its own order. MPEG-4 Part 2 chunks holding more than one
frame (DivX's packed bitstream) are handed on as they are; `pieria_avi::Unpacker` takes them apart
where they're decoded (`avi-copy.md`). At most 100 streams are read, as
data chunk codes number them with two digits.

Decided 2026-12-25: empty audio chunks go on taking no time, though ffmpeg also writes them where
sound starts late, and that sound then comes early by as much. ffmpeg writes a few in ordinary files with
B-frames too, about as long as the pictures' reordering delay, which the times here leave out: counting
those would put sound that is in step 0.07 to 0.10 s late. Nothing in the header tells the two apart, and
the delay isn't known for MPEG-4 Part 2, nor for H.264 that doesn't state it.

Why: AVI holds older films that Melete libraries still have, and its specifications are free
and short. A crate of its own follows the repo's pattern of one crate per container (Matroska,
MP4, transport streams, Ogg); WAV's reader lives in `pieria-pcm`, which decodes samples and is
the wrong place for a container of many codecs, and the few fields of `WAVEFORMATEX` AVI needs
don't warrant a dependency on it. OpenDML's indexes are preferred because they reach past 4 GB
and `idx1` covers the first part only. Reading in the file's order keeps reads sequential; the
streams interleave differently from ffmpeg's, which takes the earliest time first, but each
stream's chunks and times are the same. An index was once
trusted by its first entry alone: where the rest was wrong, sound was decoded from the wrong bytes
or ended early, and ffmpeg played such files whole. Looking at every entry would read all over a
large file. Leaving out a chunk cut short, where ffprobe hands it
out marked corrupt, keeps broken data from a decoder, as Pieria's other readers do.

Date: 2026-12-10
