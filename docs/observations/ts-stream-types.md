# Which transport stream types ffprobe names alone, as observed

ffprobe 9.0.2 was given ffmpeg's transport streams of AC-3, E-AC-3, AAC in ADTS, MP2 and DTS
(`crates/pieria-audio/tests/files`), each with its program map rewritten to 11 stream types
without descriptors: 0x05, 0x06, 0x80, 0x81, 0x82, 0x83, 0x86, 0x87, 0x8A, 0xA1 and 0xEA. Its
codec names, and whether ffmpeg decoded any samples:

| Type | ffprobe's name | Decoded |
|---|---|---|
| 0x05 | data, whatever the packets hold | nothing |
| 0x81 | `eac3` for E-AC-3 frames, `ac3` for anything else | AC-3 and E-AC-3 only |
| 0x87 | `eac3`, AC-3 frames included | AC-3 and E-AC-3 |
| 0x8A | `dts`, whatever the packets hold | DTS only |
| 0xEA | `vc1` video | nothing (the packets were audio) |
| 0x06, 0x80, 0x82, 0x83, 0x86, 0xA1 | the codec the frames show, MP2 included | all five |

ATSC A/52, annex A, assigns 0x81 to AC-3 and 0x87 to E-AC-3. The probe now names 0x05, 0x81,
0x87 and 0x8A as ffprobe does: 44 of the 55 files match, where 29 did before. The 11 that
differ:

- **Type 0xEA:** ffprobe names it VC-1; the probe doesn't read VC-1 and leaves it `ts.EA`, for
  a host to ask ffprobe.
- **MP2 under the types the frames decide:** ffprobe names it `mp2`; the probe names private
  data only by sync words that tell a codec apart, and MPEG audio's is ADTS's, so it leaves
  them `ts.06` and the like.
