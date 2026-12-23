Decision: Use the same explicit choice on init-source and every
fragment-source call. Keep --dolby-vision for unchanged delivery.
Reject multiple choices and reject all three on segment-source.

- --dolby-vision-81 requires single-track Profile 7. Reuse the existing
  Profile 8.1 writer to rewrite the configuration and each picture's
  metadata for a single layer. Drop the enhancement layer. Leave the
  compressed base picture alone.
- --dolby-vision-base keeps a compatible, explicitly signalled HDR10
  or HLG picture. Write hvc1 with the matching colour description and
  remove the Dolby Vision record, RPU and enhancement units. Reject
  Profile 5, contradictory colour information and missing signalling.

Check each source picture before discarding data and check the output
again. Keep metadata predictions local to each fragment so an out-of-order
request cannot depend on an earlier segment. The host still owns source
access and should check both the map and first fragment before offering
a playlist. Existing byte and time limits apply.

Why: Some clients can show only single-layer Dolby Vision or the HDR
base. Both choices lose enhancement detail and neither tone maps to SDR.
A host must choose deliberately and keep the original available.

Date: 2026-12-23
