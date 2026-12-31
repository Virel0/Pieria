Decision: `remux` and `transcode` into segments treat a file that was cut short, as a download that
stopped or a recording that was interrupted, as one that ends there. They write every whole frame it
holds, finish the list, say on standard error at which byte the file ends, and exit with status 0.
`transcode`'s summary gives that byte as `cut_short_at`. `probe`, `keyframes` and `packets` describe
what the file holds.

- **A cut** is where reading met the file's end and the container says there was to be more: a
  Matroska segment, or an MP4 file's last top-level atom, that runs on past it. A Matroska segment that
  doesn't say how long it is may end anywhere. A fragmented MP4 file is cut too where its last
  fragment comes without its data. Decided 2026-12-29: so is an ASF file whose data packets go on past its end.
- **Damage** in a whole file, such as a size that runs past its end, is still status 5. So is a
  Matroska element of over 16 MiB that would take in the rest of a file that long, and a cluster
  whose size takes in the next one.
- **One whole file** (`--format mp4` and `mkv`, `convert`) is still status 5, as what's written would
  pass for the complete film. That holds even where every frame there reads, as in a Matroska file
  that ends between two clusters before its segment does. MP4 without fragments lists its samples, so
  there only a missing one counts.
- **Subtitles** burned in from a file cut short are those it holds, in jobs that write segments.
- **Starts after the cut** have no segment. A run asked only for those is status 5.
- **A later run** finds its keyframe in a Matroska file by walking the clusters, as the cues come last
  and are lost.
- **The tracks** end where the first frame the file lacks was to be when they're copied together, and
  each where it ends itself when the audio is made anew.
- **Not seen**: a cut that falls between two fragments, or two clusters of a segment that doesn't say
  how long it is, or up to seven bytes after. Nothing in the file differs then from one that ends
  there.
- **Not covered**: AVI, and MP4 with its index at the end, can't be read without the part that's lost.
  `keyframes-source --avc-idr` still refuses an index that points past the file's end.

Why: a partial download can be watched as far as it goes, and ffmpeg plays one. Ending without a word
would hide that part of the film is missing, so the job says so. A host that asked for a segment
after the cut finds it missing from the finished list.

Checked against ffprobe on a 30-second film cut at about 60% of its bytes. From Matroska both copies
and transcodes have its 444 pictures and 865 audio frames. From MP4 with its index in front they have
391 pictures; ffprobe counts one more, of which the file holds only a part. From fragments they have
410 pictures, and ffprobe stops at 362, where the sound stored after them is missing.

Date: 2026-12-27
