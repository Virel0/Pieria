# QuickTime's version 2 sound description, as observed

Apple's QuickTime File Format describes the version 2 sound description field by field, except
one. Its text speaks of `audioSampleRate`, the rate as a 64-bit float, but its list of fields
leaves it out, and the fields it lists come 8 bytes short of where the description's own
`sizeOfStructOnly` field says its extensions start. This record places that field.

## Files observed

Each holds a quarter of a second of generated tone:
- **ffmpeg's QuickTime muxer:** AAC in 5.1, 16-bit PCM in 5.1, and 24-bit PCM at 96 kHz, which
  it writes with version 2 descriptions;
- **Apple's, through `avconvert`'s passthrough preset:** 16-bit PCM in mono and 5.1, and 24-bit
  PCM in mono, from WAV files.

ffprobe, used as a black box, reported each file's sample rate, channels and bits.

## Fields

After the common fields and version 0's, which hold Apple's fixed values (3, 16, −2, 0, 65536)
in all six files:

| Bytes | Observed | Confirmed by |
|---|---|---|
| 4 | `sizeOfStructOnly`: 72 | in every file, the extension atoms, or the description's end, start 72 bytes from the description's start, its header included |
| 8 | a 64-bit float | 48000 or 96000: ffprobe's rate for each file |
| 4 | `numAudioChannels` | ffprobe's channels: 1 or 6 |
| 4 | `always7F000000` | `7F000000` |
| 4 | `constBitsPerChannel` | ffprobe's bits for PCM, 16 or 24; 0 for AAC |
| 12 | the flags and the bytes and frames per packet | not interpreted |

The fields Apple lists after `sizeOfStructOnly` take 28 bytes; with the 8-byte rate between
it and `numAudioChannels`, they end at 72, where `sizeOfStructOnly` says. Pieria still goes to
the offset `sizeOfStructOnly` gives, so a description with more fields reads too.
