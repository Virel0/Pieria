Decision: Offer `keyframes-source 0 --m2ts-avc` and
`segment-source 0 1 first|START_NS end|END_NS --m2ts-avc` for short
M2TS clips. Both commands read and validate the entire clip on each
request, up to 12 MiB. Count presentation and decode times from the
earlier first presentation time. Report that origin as zero and allow
only exact subsequent IDR times for numeric boundaries. The ordinary
transport index keeps its original clock.

Why: A transport can start at a nonzero time and mark an open group
for random access. A cut served in isolation needs a verified IDR,
the right parameter sets and a consistent clock across both tracks.
Require one stable program with progressive 8-bit 4:2:0 AVC followed
by 48 kHz stereo AAC LC in ADTS. Check continuity, one slice per
picture, fixed parameter sets, a regular video clock with integral
90 kHz steps, and continuous complete audio frames. Assign each AAC
frame by its own time even when a PES spans a cut. Use the existing
writer for 188-byte packets and fresh tables. No input paths, cache
files or other transport PIDs pass to the output.

Keep the 16 MiB output limit. Reject longer sources, unverified
formats, clock jumps and unsupported cuts so the host can fall back.
A full-length movie needs an index supporting bounded seeks.

Date: 2026-12-23
