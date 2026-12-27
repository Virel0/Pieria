Decision: Extend high-rate host AAC to plain 192 kHz TrueHD stereo and
5.1. Convert input positions and pre-roll to the 48 kHz output clock
with the actual rate ratio. Preserve the existing per-cut filter,
speaker checks, decoded duration and byte budgets.

Why: A four-to-one conversion needs four source samples per AAC sample.
The first source position must land on an output tick and a partial
filter block must drain at the end. The DTS-HD route keeps its existing
limits until it has equivalent coverage at that rate.

Date: 2026-12-26
