Decision: Spend a remaining partial search batch on the original
48 KiB step boundaries. When the video search has to refine a short
lead or exhausts its budget, check the last 1.5 MiB of the selected
12 MiB packet window first, provided that it ends inside the source
and this is a distant cut with a known end.

If the suffix has complete matching tables and a complete last
audio PES on the opening clock, count all its 48 kHz AAC-LC frames.
Decline early when even the last complete frame ends before the cut.
An incomplete final PES cannot supply audio outside the window.
An inconclusive suffix cannot refuse the cut on its own. Reuse those
bytes while filling the window and retain every transport, clock,
IDR, picture and audio check before writing output.

Why: The last decode clock needed for a seek can fit even when
another full search batch cannot. Conversely, video can fit and
still leave audio outside the window. Reading the suffix first can
save most of a failed read. It can also fetch up to 1.5 MiB that an
earlier stop would have avoided. The 22 steps, total search budget,
single contiguous window and 1 MiB picture limit remain unchanged.

Date: 2026-12-27
