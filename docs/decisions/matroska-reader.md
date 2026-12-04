Decision: Pieria reads Matroska and WebM with its own reader, `pieria-mkv`, written from RFC
9559 and RFC 8794, rather than the matroska-demuxer crate. It reads only the elements that
describe a file whole, each within the limits and only after checking the file is long enough to
hold it; clusters and the rest are stepped over by their size, and the seek head finds what a
cluster of unknown size hides.

Why: matroska-demuxer is careful code (no unsafe, no unwrap, no panics) and permissively
licensed, but vetted against Pieria's rules it fell short. It doesn't read attachments, which
Melete's subtitle fonts need, or the block addition mappings that carry Dolby Vision's
configuration. It sizes allocations by the file alone, with no limits. Some of its errors carry
text from the file. It isn't fuzzed and has one maintainer.

Date: 2026-12-04
