Decision: Read up to five 48 KiB steps in one host request, retaining
the original timing check at every step. Use only the bytes through the
first successful step. Extend the 192 KiB opening to 576 KiB and then
1.5 MiB when needed. Reuse it for cuts that begin at offset zero.

Why: At higher bitrates, a two-second cut can otherwise take hundreds
of round trips. A seek probe can also begin deep inside a large video
picture. No timestamp in the first 192 KiB is insufficient evidence to
discard the upper half of a file. Start with 48 KiB, then look for the
next decode timestamp in bounded batches. Refuse an inconclusive search
after 1.5 MiB per probe or 4,325,376 bytes across probes. At EOF the
search may safely step back to earlier bytes.

The probe is only a hint. Keep the independent 12 MiB packet window,
1 MiB picture cap and full table, clock, group and audio checks. At most
192 KiB beyond the last checked step may be fetched in the same batch.
A cut that includes an oversized picture, or needs it to verify a
boundary, can still be refused.

Date: 2026-12-26
