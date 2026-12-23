# DTS file wrappers

The DTS core and extension syntax is read according to ETSI TS 102 114, as in
`pieria-headers`. The outer file structures below were identified by observing
media headers and comparing results to ffprobe as a black box.

## DTS-HD

Twelve files spanning core, ES, Express, High Resolution and Master Audio started
with `DTSHDHDR`. Each chunk's eight-byte name was followed by an unsigned eight-byte
big-endian payload size. Advancing by that size from the end of the header found
the next chunk, including `AUPR-HDR` and `STRMDATA`. The latter started with either
a DTS core or a DTS-HD substream sync word.

The following offsets are relative to the start of the first `AUPR-HDR` payload.
All fields are big-endian.

| Bytes | Meaning | Cross-check |
| --- | --- | --- |
| 3–5 | Presentation rate | The core or first asset's 48,000 Hz |
| 6–9 | Coded frames | For constant-rate cores, payload size divided by core frame size |
| 10–11 | Samples per frame | 512 for the cores, 4096 for Express |
| 12–16 | Playable samples per channel | Complete FFmpeg PCM output length |
| 19–20 | Priming samples per channel | First packet's skip count in ffprobe |

The product of the two counts divided by the rate matched ffprobe's format
duration within one microsecond across all twelve files. Eleven had 1,024
priming samples. The Express file had zero. The playable count excluded those
samples and any final padding. A shorter header or a zero playable count leaves
the end to the stream. The first frame's speakers and extensions
identify discrete surround, including XCH. A core with ES mastering but no
channel extension was reported as plain DTS by ffprobe.

## Native playback

Complete float32 output on the twelve short files had the same length
as FFmpeg 9.0.2 on arm64 macOS. The eight Master Audio results matched
byte for byte across 202,564,784 bytes. The other four differed by at
most 0.00000522 in absolute sample value. For every file, a one-second
window starting at one second matched that slice of the full native decode.

One warmup and three measured runs alternated which CLI went first.
Both wrote interleaved float32 to the null device. Each run included
process startup. Summing per-file medians gave 1,007 ms for the release
Pieria CLI and 1,218 ms for FFmpeg. Peak process RSS reported by wait4
was 4.30 MiB and 16.14 MiB respectively. These measurements describe
only these short inputs on this host.
