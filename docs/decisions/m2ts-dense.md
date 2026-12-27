Decision: When the shorter M2TS lead saves at least one full opening
probe (1.5 MiB), use it even if the longer lead alone would fit in
the packet window. Keep the existing minimum lead and all read limits.

Why: Two adjacent dense groups can fit separately but exceed the
window together. The shorter lead leaves more space for the next cut.
Keep the longer lead when the saving is small to retain more table
and audio history. Require the same clock, program, cut and audio
checks for either position.

Date: 2026-12-26
