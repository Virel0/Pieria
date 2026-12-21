Decision: `pieria_probe::packets`, and `pieria packets FILE [STREAM] [--intervals SPEC]`, list
one stream's packets within stretches of time, as ffprobe's `-show_packets` with
`-read_intervals` does (`docs/observations/packet-intervals.md`): each packet's presentation
and decode times and keyframe flag, in decode order. `SPEC` is written as ffprobe's is
(`START%END`, `START%+SECONDS`, `START%+#N`, `START%`, `%END`), times on the file's timeline as
`start_ns` gives it. A stretch starts at the keyframe shown at or before its start, or at the
stream's first keyframe if none is, and stops before the first packet in decode order whose
time is at or past its end: its presentation time, or its decode time where it has none.

Each stretch is read from a seek point: Matroska from the stream's cue point at or before the
start, or a walk of the clusters from the first where it has none; MP4 and AVI from their
sample tables and index, held in memory, reading only the AVI chunks whose index doesn't say
whether they're keyframes (and the fragments' headers of a fragmented MP4 file); an MPEG-TS
file, which has no index, from a packet boundary found by bisection, each look reading a few
kilobytes for the stream's next PES packet with a time, then scanning forward. Where no
keyframe comes between that point and the start, the search starts again a second earlier,
then two, four and so on, down to the file's start; each try stops at the first packet decoded
after the start, as no keyframe after it can be shown at or before the start. A transport
stream packet is a keyframe where its first transport packet is marked as a random access
point or its codec's headers start one (H.264, HEVC, MPEG-2 and VC-1), as `pieria keyframes`
tells them; other video codecs' keyframes are known only by the mark. Each transport stream
packet listed is a PES packet, which for audio may hold several frames.

Matroska stores no decode times, so they're worked out from the presentation times and the
stream's reorder count: the packet `n` places into a stretch, `n` at least the count, is
decoded when the `(n - count)`th earliest presentation time among the stretch's packets is
shown, as ffprobe gives it; the first `count` packets, for which ffprobe gives none, that many
frames before the earliest, which is where MP4 stores them. AVI gives decode times from its
frame count and no presentation times, as ffprobe does.

Three of ffprobe's ways aren't followed. A transport stream's stretch starts at the keyframe
before its start, where ffmpeg starts near the time asked, often at a frame that can't be
decoded first. A stretch with no start begins at the stream's start, where ffprobe goes on
from the previous stretch, after the packet that ended it. A transport stream's audio is listed
one PES packet at a time, where ffprobe lists each frame it finds in them: three to a PES
packet in the test file.

Why: Melete copies video into HLS segments that start at keyframes and asks ffprobe for the
keyframe at or before each segment's start (`START%+#1`), with its decode time. Reading from a
seek point keeps that fast on a large file; listing a transport stream's keyframe rather than
the frame near the time is what a host cutting there needs.

Date: 2026-12-19
