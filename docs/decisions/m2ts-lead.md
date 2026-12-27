Decision: In the M2TS window search, reduce the minimum saving for
the shorter lead from 1.5 MiB to 1 MiB. Keep its upper search bound.
Use at most two of the remaining seek steps to try advancing the
start by 768 KiB, then 384 KiB, within that bracket. Only advance
on a video clock that leaves between a third of a second and one
second of lead.

Why: The first candidate depends on the length of the rest of the
movie. Even when a cut fits, the first candidate can leave too
little room to check the next IDR and the last audio packets.
The smaller advances can recover this space without another pass.
They can also cost extra host reads. Keep the 22-step and aggregate
probe budgets and the single 12 MiB packet window. Check the tables,
clocks, pictures, boundaries and audio as for every other cut.
A missing table, incomplete soundtrack or oversized group still
requires fallback.

Date: 2026-12-26
