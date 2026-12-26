Decision: Accept `aac-mix30:INDEX` and `aac-mixquad:INDEX` with the
[normal stereo mix](host-stereo-mix.md). Limit these selectors to
48 kHz, 16- or 24-bit DTS-HD Master Audio with an explicit absence of
DTS:X. Require left, centre and right for 3.0. For quad(side), require
the front pair and the surround pair. Verify the positions both at the
probe and for every decoded block. Use the existing stereo encoder and
host read limits.

Why: Three channels could include a subwoofer and four channels could
include a rear centre. Each would require different weights. Check the
exact beds verified with the generated 3.0 and quad(side) fixtures.
Other layouts keep their existing handling.

Date: 2026-12-25
