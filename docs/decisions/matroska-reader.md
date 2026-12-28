Decision: Pieria reads Matroska and WebM with its own reader, `pieria-mkv`, written from RFC
9559 and RFC 8794, rather than the matroska-demuxer crate. It reads only the elements that
describe a file whole, each within the limits and only after checking the file is long enough to
hold it; clusters and the rest are stepped over by their size, and the seek head finds what a
cluster of unknown size hides. Frames are handed out as their codec expects them: header
stripping is undone, and frames and codec private data compressed with zlib are decompressed
with `pieria-inflate`; tracks compressed with bzip2 or LZO, which RFC 9559 advises writers
against, compressed twice (more than one compression encoding), or encrypted, are refused. Each
frame says where it sits among the frames laced into its block, so a reader can place it within
the block's duration without holding the block. A title or date that isn't valid is dropped
rather than failing the file, and a segment of unknown size ends where the file does, even
inside an element's header. A file cut short, such as a download that stopped,
reads without the cues, tags, chapters and attachments its seek head places after the clusters, if
the file ends before them or inside them; its segment information and track list it can't do
without. Its frames read up to the last whole one, and what then becomes of a copy or a transcode is
in `docs/decisions/files-cut-short.md`. Also dropped is any other value nothing needs to read the file that is
malformed or outside what RFC 9559 allows: a UUID that isn't 16 bytes or is all zeros, a tag
target type or block addition name that isn't ASCII, a mastering display value that isn't a
number in its range (chromaticity from 0 to 1, luminance from 0), a stereo mode, chroma siting or
subsampling, or highest BlockAddID that isn't a number, and a projection with any part malformed
or a rotation out of range, dropped whole as a part missing would turn the picture. A block's
additions (BlockMore) are read only for the frames handed out, not while finding keyframes or
stepping over other tracks; one with a BlockAddID that isn't a number or is 0, or without its
data, is dropped, and one cut short ends the list. They're counted against the element limit,
and their bytes, each counted with 32 more for what holding it takes, against the allocation
limit before they're copied; they come with the block's first frame alone, so a lace doesn't
copy them. Block addition mappings are counted across the file, not per track, against the
element limit, and with their bytes and the room each takes against the allocation limit, before
each is read.

Why: matroska-demuxer is careful code (no unsafe, no unwrap, no panics) and permissively
licensed, but vetted against Pieria's rules it fell short. It doesn't read attachments, which
Melete's subtitle fonts need, or the block addition mappings that carry Dolby Vision's
configuration. It sizes allocations by the file alone, with no limits. Some of its errors carry
text from the file. It isn't fuzzed and has one maintainer. Undoing the compression in the
reader gives every job that reads frames (probe, remux, subtitles) the frames their codec
expects, as ffmpeg's Matroska reader does.

Date: 2026-12-05
