Decision: During M2TS seek refinement remember which 48 KiB step
actually contains the first video decode clock in a probe. When that
clock is for the picture immediately before the requested one,
advance to its step. When it matches the requested decode
time, keep one preceding step for repeated tables. Stop refining
when the bracket has no interior step. Retain the original one MiB
minimum saving and fallback position from the initial lead search.

Why: A probe can begin far inside the preceding picture. Carrying
those extra packets into the cut can crowd out the last audio PES.
This change shortens the lead within the same 22 steps, shared
probe budget, 12 MiB packet window and 1 MiB picture limit. It can
miss sparse tables or audio. All program, transport continuity,
timing, IDR and soundtrack checks still apply before any output.

Date: 2026-12-26
