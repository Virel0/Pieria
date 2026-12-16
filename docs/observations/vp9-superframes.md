# The size fields of a VP9 superframe index, as observed

The VP9 specification draft (v0.7, annex B.2.1) gives each frame size in a superframe index the
descriptor `f(SzBytes)`, which would be a number of `SzBytes` bits, while B.4 counts the index as
`2 + NumFrames * SzBytes` bytes. So each size takes `SzBytes` bytes, in an order the draft doesn't
say.

ffmpeg's libvpx-vp9 encoder, run as a black box in two passes with alternate reference frames
(`-auto-alt-ref 1 -lag-in-frames 16`) on a generated 352x288 picture, wrote IVF chunks ending in
an index of two frames with two-byte sizes. Read with the first byte as the least significant, the
sizes of each such chunk plus the index's length add up to the chunk's length exactly (for example
5,539 + 1,363 + 6 = 6,908 bytes); read the other way they come to far more than the chunk (41,749
and 21,253). ffmpeg's `trace_headers` filter prints the same little-endian values for every index
of the committed test streams (`crates/pieria-headers/tests/files/vp9`).

So Pieria reads each size little endian, the first byte the least significant.
