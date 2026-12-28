Decision: Offer `schedule-source 0 1 --m2ts-window` and
`segment-source 0 1 first|START_NS end|END_NS --m2ts-window` over
the existing host pipes for 192-byte transports above 12 MiB through
64 GiB. Retain the exact whole-clip index for smaller files.

Why: Indexing every packet of a movie in advance would exhaust the
host budget. For a single stable program with regular progressive
H.264 pictures and 48 kHz stereo AAC LC, read a 6 MiB opening and a
1.5 MiB ending. Check the opening IDR cadence, the repeated tables and
the final presentation time. Schedule schema 1 returns provisional
`starts_ns` and `end_ns` from the earlier initial presentation time.
Refuse periods outside 0.25 through 12 seconds, over 32,768 proposals,
clock wraps and durations above one day.

A schedule cannot certify unseen data. Hosts should check selected
cuts before promising playback and handle refusal at any later cut.
Seek by video decode clock, allowing lead for a table repeat and audio.
At a partial edge discard fragments before the first tables and
complete PES starts, and discard a trailing unconfirmed PES. Check the
tables against the opening and retain all packet, picture, parameter,
timestamp and audio checks across the selected interval. Require an
actual IDR at each numeric cut. Select packed AAC frames by their own
timestamps. Return nothing for a hole, unverified boundary or mismatch.

Allow at most 22 bounded seek steps, 12 MiB of contiguous transport,
15 seconds of video and 16 MiB of output per request. No index file,
source paths, background reads or additional network access.

Date: 2026-12-24

Update 2026-12-25

For 24000/1001 fps, use 15015 quarter ticks per picture. Anchor both
orders to the original first video PTS. Recover the whole-picture decode
preroll from the first DTS. Round each absolute offset to the nearest
tick, with ties away from zero. Reject any packet or proposed boundary
off that grid. A local counter restarted at an IDR could change the phase
of subsequent pictures. The schedule counts frames per group, so an odd
group length can produce two different adjacent intervals in ticks.
Short clips use the same clock. The host protocol and limits are unchanged.

Update 2026-12-25

Support AAC LC channel configurations 1, 2 and 6 at 48 kHz. Derive
the writer setup from the opening probe and check each ADTS frame
against it. Reject changed configurations and program configuration
elements. Retain a trailing PES in a partial window when its explicit
payload length is exactly satisfied. Continue dropping packets with
an unknown length or any remaining bytes. This matters when the last
complete PES contains several AAC frames and covers the cut boundary.

Update 2026-12-28

A 60000/1001 fps picture takes 6006 quarter ticks. Neither 1501 nor 1502
ticks alone gives the rate. For transport video, use the header rate for
both frame rates when it gives this exact fraction and the opening PTS
agree. Require both odd and even distances from the first presentation
and a common gap of 1501 or 1502 ticks. This uses the same eight packets
as the ordinary probe. Keep the usual estimates for ambiguous input.

Use the existing quarter-tick clock and whole-picture preroll checks
for this rate on the H.264 and HEVC paths. Each requested range must
still agree with the original clock. Keep all existing limits.
