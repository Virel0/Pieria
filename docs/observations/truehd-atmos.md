# TrueHD's access units and Atmos signal, as observed

Dolby TrueHD has no free specification, and this project uses free specifications only (`docs/decisions/codec-headers-free-specs.md`). What `pieria-headers` reads of it was learned by observing files, as written here. No specification text of any kind was consulted for TrueHD. The model that wrote this code may have met descriptions of the format in its training. Every field it reads is one confirmed below against files from two independent encoders and ffprobe's reports. Nothing else in the stream is interpreted.

## Files observed

- **Dolby's encoder:** three TrueHD tracks from demonstration discs posted for testing and linked from the Kodi wiki's samples page. Two are Atmos demos that ffprobe calls "Dolby TrueHD + Dolby Atmos", and one is a plain 7.1 channel check that ffprobe calls TrueHD with no Atmos. They aren't in the repository; the first 20 seconds of each were copied out locally as raw TrueHD and into Matroska with ffmpeg as a black box.
- **ffmpeg 9.0.2's TrueHD encoder:** stereo, 5.1 and 7.1, a second of generated tone each, raw and in Matroska. None has Atmos. `tests/files/make.sh` makes a 5.1 one for the tests.

That's six streams: 75,600 access units and 817 major syncs.

## Access units

| Bytes | Observed | Confirmed by |
|---|---|---|
| 0–1 | 4 bits, then a 12-bit length | the length times two, in bytes, leads from unit to unit to the exact end of all six raw streams. In Matroska, each frame ffmpeg wrote was one unit, ending at the frame's end. The 4 bits aren't interpreted |
| 2–3 | | not interpreted |
| 4–7 | `F8 72 6F BA` in some units | a major sync. In ffmpeg's streams every 16th unit had one, and in Dolby's 128 units or fewer apart, the first unit always among them |

## Major sync

Offsets count from the major sync's first byte, `F8`.

| Offset | Observed | Confirmed by |
|---|---|---|
| 8–9 | `B7 52` | in every major sync of all six streams. A major sync without it is refused, as a form not observed |
| 10, bit `0x10` | set in every major sync of both Atmos streams; clear in every one of the other four | ffprobe's "+ Dolby Atmos" |
| 25, bit `0x01` | set in every major sync of both Atmos streams; clear in every one of the other four | ffprobe's "+ Dolby Atmos" |

Both fields agreed with ffprobe in all 817 major syncs, but the Atmos side rests on two streams from one encoder. So the reader reports Atmos only when the two fields agree: true when both are set, false when both are clear, and unknown when they differ, so that such a stream is asked of ffprobe instead.

Nothing else in the major sync is read: not the sample rate, channels or substreams. All the Dolby streams were 48 kHz 7.1, which leaves nothing to confirm those against.
