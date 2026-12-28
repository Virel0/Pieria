Decision: `pieria transcode-source` reads a single input of known size by
the [host protocol](host-reads.md) and writes HLS with the same video
pipeline, cut times and track numbers as [transcode](transcode.md).
For example, for a six second clip with video followed by AAC, to make
the last two seconds in H.264 with the audio copied, run

```sh
pieria transcode-source --video 0 --audio 1 --audio-codec copy \
  --starts 0,2000000000,4000000000 --from 2 --codec h264 --api cpu --encoder cpu
```

Pass the HLS flags without input or output names. Whole files, subtitles,
fonts and audio conversion give status 2 before a read. The host starts
each process in a fresh private working directory it alone controls.
The command creates a new `hls` directory there (mode 0700 on Unix,
subject to umask), refusing any existing entry, including a symlink.
The host owns the directory and its cleanup even if the job fails.
It should give the child only the environment and device access it needs.

The host supplies the size and answers each R request from the same
authorized source. Cache only requested pages in memory, evicting in
order of arrival. Keep up to eight 64 KiB pages for video alone. With
copied audio, share up to 192 such pages (12 MiB) between both readers
for this job by default.

For a complete source with copied audio, the host may pass
`--batch-reads` immediately after `transcode-source`. This uses up to
48 aligned 256 KiB pages in the same 12 MiB window. A miss asks for
one page, clipped at the end of the source. Check access to the whole
requested range before answering. The helper cannot tell whether nearby
pieces are available. Leave the option off for growing or sparse sources
and when the host cannot authorize a full page. A repeated or misplaced
`--batch-reads` gives status 2 before the first read, as does passing
it without copied audio.

As for a file, the job runs from the requested segment to the end,
and copied audio counts frames from the beginning even for a later
start. For MP4, [the index can supply the earlier times](mp4-copy-seek.md). Set limits on requests, bytes,
time and disk space. Stop the process and discard its output on loss of
access or exhaustion of a budget. Closing input alone does not cancel
processing of bytes already read.

A job can read more bytes than the file holds, so a budget of the file's
size stops ordinary jobs. In a trial with files of 4 and 20 Mbit/s, a
whole job read an MP4 or Matroska file 1.00 to 1.04 times with copied
audio and 1.00 to 1.13 times for video alone, fragmented MP4 the most.
From the middle of the film with copied audio, MP4 took 0.50 to 0.57 of
the file. Matroska took all of it, as its audio is counted from the
start. Tracks stored further apart than the shared pages reach can still
be read twice. In an earlier trial at 4 Mbit/s a transport stream was
read about twice for video alone, and up to three times its size from a
later segment. Allow four times the size and a margin.

J precedes a single JSON line such as `{"segments":1}`, counting the
segments made by this run. Check the count and a successful exit before
accepting the result. An interrupted read gives status 3 without J.
An output failure can leave files, including earlier complete segments.
Never reuse the directory.

Why: The host can serve a temporary or remote source without putting
its name, address or credentials on a command line. Device names stay
out of the reply. Reading nearby bytes together saves round trips,
and eviction lets a run outlive the cache. Audio and video can cross the
same interleaved data a whole segment apart. The larger window covers
four seconds at 24 Mb/s. On a delayed link a sequential read can save
three round trips per 256 KiB. A sparse seek can fetch extra bytes.
Reads farther apart can still repeat. Audio conversion currently
reopens a file, so only explicit copies and video alone are eligible.

Date: 2026-12-27
