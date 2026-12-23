Decision: `pieria segment-source VIDEO AUDIO|none first|START_NS end|END_NS`
uses the [host reads protocol](host-reads.md) to copy one HLS segment from
MP4, QuickTime or Matroska. VIDEO and AUDIO are zero-based stream indexes
from the probe report. Use `none` to omit audio. The command supports the
same stream types as the MPEG-TS writer for these containers.

Pass signed nanoseconds on the video's presentation timeline. Request
`first` to retain leading audio, or give the time of an indexed keyframe.
The end is exclusive and follows the existing segmenter's one-tick
tolerance for keyframe times. Pass `end` to copy through EOF. Stream
selection and the cuts must be valid for the supplied source.

J introduces the raw segment. Accept it only after EOF and exit status
zero. The command allows 32,768 input packets, 16 MiB of packet payloads
and 16 MiB of output. Limits include packets needed to recognize the
cut. A missing boundary or exceeded budget gives status 5 before J.
Probing and finding an index can require ranges outside the segment.
The host still bounds aggregate reads and elapsed time.

Every segment holds all the audio decoded from its keyframe on. A file may
store some of it ahead of the keyframe. MP4's tables say where. In Matroska
the command reads on from the keyframe's cluster until the first audio frame,
and if one is missing before that, starts over from the cue before. Those
files cost up to one more cue interval of reads for each segment after a seek.

Each call starts the transport counters afresh. Mark discontinuities
between independent segments in the playlist. For a seek the command
also signals the counter reset on the first packet of each PID.

Why: A host can build just the segment a viewer requests, even for a
temporary file. Keeping the complete bounded answer until the cut is
confirmed prevents a failed read from publishing part of a segment.
Pieria needs no filename, credentials, network access or output folder.

Date: 2026-12-22
