Decision: Keep the closest observed decode timestamp with between a
third of a second and one second of lead when seeking to a distant
M2TS interval. Use that position only when the aggregate search
budget runs out or the usual position would consume the entire packet
window before reaching that timestamp.

Why: The second before a valid group can cost more bytes than the
group itself. The shorter lead can still contain repeated tables and
packed audio. Treat timestamps only as hints. Read one consecutive
window, verify the program and clocks, check both cut boundaries and
require complete audio coverage. Never bypass a transport error or
relax a limit to play the burst itself.

Date: 2026-12-26
