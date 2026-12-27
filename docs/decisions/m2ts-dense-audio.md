Decision: For a distant M2TS cut, keep the first usable video clock
between one twelfth of a second and one second before the requested
decode time. Remember its upper search bound. After finding the usual
one-second lead, test a saving of at least one MiB if needed, then
bisect the remaining interval. Advance by at most one probe span per
step. Keep the longer lead if the saving falls short. If the initial
search runs out of bytes, keep its observed shorter lead as before.

Why: A dense group can fit within the packet window but leave too little
room for the preceding pictures, the next IDR and the final audio PES.
Two fixed advances can leave too much preceding data. A smaller lead
can fit more intact cuts, at the cost of extra seek requests. Sparse
tables or long packed audio can still require fallback. Every chosen
position needs the same program, continuity, clock, picture and audio
coverage checks before output. Keep the total 22 search steps, shared
probe byte limit and single 12 MiB packet window.

A probe in the bisection that meets damage or no clock ends that
direction. It does not refuse the cut, as a lead is already known.

Date: 2026-12-26
