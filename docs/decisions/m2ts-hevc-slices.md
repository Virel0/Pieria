Decision: Allow the HEVC M2TS window to copy pictures split into up
to sixteen independent slices, including IDRs. Keep one sample per
picture. Use the same slice starts as the opening IDR, in increasing
raster order. For multiple slices refuse tiles. Continue to require
matching parameter sets and static HDR messages at every entry point.

Why: A parallel encoder can divide each picture into rows of coding
tree blocks. Treating only the last slice as the picture rejects the
earlier slices as unexpected prefix data. Keep every slice in order
after the prefix messages. Require one first slice and agreement on
NAL type, layer, output, coding type, picture order and references.
Fixed starts let a later seek reject a missing or reordered slice
without decoding the picture. Slice headers cannot establish that
the coded blocks themselves are intact.

Bound the extra header work per picture. Keep the 1 MiB picture,
12 MiB packet window and 16 MiB output limits. No extra source
ranges or host options are needed.

Date: 2026-12-28
