Decision: `pieria init-source VIDEO AUDIO|none` returns an HEVC initialization
segment. `pieria fragment-source VIDEO AUDIO|none first|START_NS end|END_NS SEQUENCE`
returns one media fragment. Both use the [host reads protocol](host-reads.md)
and send J followed by binary bytes through EOF only after a successful copy.
Use the same source generation and zero-based stream indexes for every request.
`SEQUENCE` is the one-based fragment number in the playlist, a positive u32.
A retry or seek keeps this number. Use the same signed nanosecond keyframe
boundaries as `segment-source`. The last boundary is exclusive.

Use the initialization segment as the HLS map. Each media response contains
one styp, moof and mdat, even when several groups of pictures fit the interval.
Only the first picture is marked as a seek point. All tracks move forward ten
seconds to accommodate early decode times. Keep this timeline continuous
between fragments. An open group may put pictures displayed before a clean
random access point after it in decode order. Do not advertise independent
segments for such material. A player starting at that point can discard those
leading pictures.

The inputs are Matroska and MP4 (including compatible QuickTime files) with
one configured HEVC video selection and optional AAC, AC-3 or E-AC-3. An hvc1
map carries one linked VPS, SPS and PPS and keeps the other hvcC arrays. Exact repeats
of those sets are removed from samples. The copy keeps in-band SEI, including
HDR metadata, and writes colour, mastering display and light level boxes where
the source supplies that information. Matroska coordinates and luminances are
rounded to the nearest units of the MP4 boxes. Separate enhancement tracks, Matroska block
payload additions, changing parameter sets and unrepresentable mastering data
are refused. No tone mapping is performed.

For Dolby Vision append `--dolby-vision` to both commands. The flag requires
one HEVC track in profile 5, 7 with compatibility ID 6, 8.1 or 8.4.
Without the flag, refuse Dolby Vision. Copy the version 1.0 dvcC or dvvC record unchanged to dvh1. Require
one uncompressed RPU per picture, validate the CRC and prediction references
within the fragment and keep the original NAL bytes. A Matroska track may
have just the configuration mapping. For Matroska and MP4, validate the first sync
sample (up to 4 MiB). When an empty MP4 hvcC leaves all three parameter sets in that
sample, build the map from the VPS, SPS and PPS ahead of its first slice.
Only four-byte NAL lengths are supported for this recovery. At each Dolby
Vision MP4 seek include audio due from the keyframe's decode time even if
the file stores that audio ahead of the video. The host must choose a Dolby
Vision player, especially for profile 5 with no compatible base picture.
This path does not perform profile conversion or render the dynamic metadata.

Profile 7 requires base, enhancement and RPU flags in a dvcC record.
Copy each type 63 NAL, including its inner HEVC header, unchanged after
the base picture and before its RPU. Require an enhancement picture in
every access unit and an independently configured enhancement random
access point with a linked in-band VPS, SPS and PPS on keyframes.
Check each enhancement slice against that picture parameter set. Fail a fragment
if the layer is absent, malformed or signalled inconsistently. Separate
enhancement tracks and arbitrary layered HEVC remain unsupported. Playback
requires a device able to decode this dual-layer representation.

The 32,768 packet and 16 MiB input payload limits of `segment-source` apply.
Each response is limited to 16 MiB. Only a Dolby Vision media fragment raises
the payload and response ceilings to 24 MiB because one keyframe group may
already exceed 16 MiB. The caller separately bounds total reads
and time, chooses shorter cuts for high bitrates and handles a failed request.
Run `python3 bench/host_hevc.py` with a debug CLI build, ffmpeg with x265 and
ffprobe to exercise PQ and HLG in both containers with open and closed groups.
The same check also compares AC-3 and E-AC-3 packets in both containers.

Why: The host can serve distant seeks from verified ranges without handing
credentials to the remuxer, importing the file or retaining a process between
requests. A stable map and explicit sequence number let requests run out of
order. Rejecting unsupported changes avoids advertising a description that
no longer matches the samples.

Date: 2026-12-22
