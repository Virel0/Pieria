Decision: Pieria decompresses zlib and deflate data with its own crate, `pieria-inflate`, written
from RFC 1950 and RFC 1951 alone, without reading any other implementation. It decodes Huffman
codes by table lookup; refuses oversubscribed and incomplete codes, except the lone one-bit code
RFC 1951 allows; refuses zlib streams that need a preset dictionary; checks the Adler-32
checksum; and ignores bytes after the stream. The output is built in memory in a buffer that
grows by doubling but never past `Limits::max_allocation`, so a decompression bomb ends in an
error at the limit rather than taking the memory.

Why: Matroska tracks compressed with zlib, which older mkvmerge versions wrote for subtitles by
default, are the first need, and more containers store zlib data. Deflate is two short RFCs and
a few hundred lines. Owning it puts every allocation under the host's limits, keeps its errors
free of the data's content, fuzzes it with the rest of the engine, and adds no dependency to vet
and follow.

Date: 2026-12-05
