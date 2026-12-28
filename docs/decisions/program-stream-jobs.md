Decision: `pieria keyframes`, the jobs that read audio (`loudness`, `pcm`, `silence`, `convert`)
and the stills (`trickplay`, `black-frames`) take MPEG program streams.

Video is MPEG-2 alone. A program stream cuts video into packets anywhere, so
`pieria_ts::ps::each_picture` puts the stream together and cuts it at each picture's own headers,
both fields of a frame coded as two pictures together. A packet's time belongs to the first
picture whose start code begins in it (ITU-T H.222.0, 2.4.3.7). The others' times are counted
from it in the order the frames are shown: B-pictures before the I- or P-picture they follow, each
for as many fields as its flags say (ITU-T H.262, 6.3.10), at the rate of the sequence header it
came after. A time that comes with a frame's second field is one field after the frame's, or else,
where another frame starts in the same packet, that one's: ffmpeg's muxer counts both fields as
one picture. Without a time for the first field to tell by, it's taken as the other frame's. A
keyframe is an I-picture. Only a
packet's own decode time is given. H.264 and HEVC in a program stream are refused by these
jobs until a host needs them, and MPEG-1 video has no decoder here.

Audio is AC-3 and E-AC-3, with DVD's header or without, DTS, MPEG audio of every layer, AAC in ADTS and DVD's LPCM at 16, 20 and
24 bits, laid out as observed (`docs/observations/program-stream.md`). Samples left over at a
packet's end wait for the next packet, but not across a join: where the clock starts again, or goes
back by any amount and the stream's time doesn't go forward. LPCM's header can't tell that, being
the same in every packet, and samples put together across a join would leave the channels
swapped from there on.

A window (`pcm --from`, `black-frames --start`) is sought by the packs' clock references, by
bisection. For stills the reading starts at least 5 seconds before the time, further back until a
keyframe with a sequence header comes at or before it, and otherwise at the file's start. For
sound it starts 2 seconds before, for AC-3 and DTS, whose packets say where their first frame
starts. MPEG audio's and LPCM's don't, so those are decoded from the start. Keyframes take a walk
of the whole file, as in a transport stream.

Where the clock starts again, in VOB files joined end to end, everything goes on along one
timeline (`program-stream.md`).

Why: A host that describes these files with Pieria has the same jobs to do on them as on any
other. Decoded audio matches ffmpeg's (LPCM to the bit), and previews and black frames fall at the
same times. Seeking matters on DVD's gigabyte files, where reading up to a window near the end
would take longer than the decoding. A frame's time taken from its packet alone would leave most
frames of a low-rate file without one.

Date: 2026-12-24

Update 2026-12-28

These jobs and `transcode` take MPEG-1 video from every container they take MPEG-2 from, decoded on the
processor (`mpeg2-decoder.md`). Its pictures are always whole frames, so each has two fields.
