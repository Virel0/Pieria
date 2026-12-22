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

The product of the two counts divided by the rate matched ffprobe's format
duration within one microsecond across all twelve files. No assumption about
the meaning of later bytes is needed. The first frame's speakers and extensions
identify discrete surround, including XCH. A core with ES mastering but no
channel extension was reported as plain DTS by ffprobe.

One Express asset signalled six channels in its descriptor. ffprobe reported
two channels for both the stream and the first eight decoded frames. This
probe reports the signalled asset layout. A player choosing an output layout
should check the decoder's output when it can differ from that descriptor.
