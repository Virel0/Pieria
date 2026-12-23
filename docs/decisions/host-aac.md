Decision: Accept `aac:INDEX` as an explicit request to convert a selected
48 kHz TrueHD stream to stereo AAC LC in a host segment. A bare index
still requests a copy. `none` means video only. A host must use the same
stream indexes and video options for the map and each media request.

```text
pieria segment-source 0 aac:1 first 6000000000
pieria init-source 0 aac:1
pieria fragment-source 0 aac:1 first 6000000000 1
```

Use the [host protocol](host-reads.md) for AVC in MPEG-TS or HEVC in
[fragmented MP4](host-fragments.md). The process sees no source name,
URL or credential. The audio and video passes share up to 512 private
64 KiB pages for one request. The host still limits total reads and time.
No media file or cache survives a request.

The selected track must have a stable supported bed of one to eight
channels. An MP4 track may leave the channel count to the TrueHD major
sync. Check every decoded block. Duplicate mono, keep stereo or downmix
using the normalized stereo matrix. Encode AAC LC at a target average
of 192 kbit/s. This lossy preview drops Atmos objects. Keep the original
available for direct playback. An init map establishes a description only.
An unsupported track or failed decode must fail the media request before
any bytes of the segment are sent. Never try another track automatically.

Use the first 1,024-sample boundary at or after each cut on the absolute
48 kHz timeline. Use the selected video's duration for the last interval,
falling back to the container duration when the video duration is unknown.
Warm up the encoder with up to four prior frames and give it one extra
frame at the end. Discard warmup and encoder delay. Allow up to 250 ms
of silence for a late start or early finish at the file edges and up to
2 ms for timestamp rounding between blocks. Refuse an empty window,
an incomplete intermediate tail, a larger gap or reported damage. A
decoder can skip corrupt input without reporting every damaged sample.

Limit a converted interval to 15 seconds and decoded input to 30 seconds
including pre-roll. Sparse indexes, long groups of pictures or high
bitrates can exceed these budgets and require another playback route.

Why: A player that cannot decode TrueHD can still display the original
video. A shared sample clock lets adjacent requests agree even when the
host seeks. Another track can outlast the selected video by minutes.

Date: 2026-12-22
