Decision: Pieria may run a job on several threads, started with `std::thread::scope` for that
job and joined before the call returns, with no thread-pool crate and no thread left running
afterwards. Threads are used in two ways:

- **Pipelined stages,** as ffmpeg runs its demuxer, decoder and output apart: one thread reads
  (frames from a container, or a file's bytes) while the calling thread does the rest of the
  job, such as a remux's muxing and writing. `pieria pcm` reads and decodes on one thread, and
  mixes, converts and writes on the calling thread.
- **Frame-parallel decoding,** where a codec's frames decode on their own: worker threads
  decode a share of frames each while the calling thread takes their results in order. FLAC's
  frames are independent outright, as are ALAC's, WavPack's and Monkey's Audio's. Musepack's build on one another and take so
  little time that they decode on one thread. AC-3's and E-AC-3's frames parse independently (every block
  state starts afresh, and dither starts from the frame's own CRC words), but the inverse
  transform chains them: each frame's first block adds the second half of the previous frame's
  last transform. That half depends on that last block alone, so a worker that first decodes
  the frame before its share, output thrown away, holds exactly the overlap a single thread
  would. DTS core is split the same way only once its carried state (filter bank history,
  prediction history) is shown to be rewritten entirely by one frame; until then it decodes on
  one thread. PCM isn't split: decoding it turns bytes into samples, so only its reading is
  pipelined.
- **Stream-parallel decoding,** where a track is several independent decoders: an Opus
  multistream track's streams (RFC 7845, 5.1.1) each decode their own part of every packet, so
  `StreamDecoder::decode_threaded` shares them between its threads, the calling thread splitting
  each packet into the streams' parts and putting their blocks together in order. A batch of
  16 packets goes to the workers at a time, two batches ahead. A packet whose parts don't split
  is an error no stream decodes, and a stream that fails gives the first error in stream order
  after every stream has decoded its part, on one thread as on several, so the results match
  for every thread count. A worker holds its streams' state, so one that stops unexpectedly
  ends the job with `Error::Thread` instead of being stood in for. A track of one stream only
  has its reading pipelined: its packets depend on the ones before.
- **Row-parallel decoding,** where a picture's parts decode apart: MPEG-2 video's slices each
  reset every predictor and stay within one macroblock row (H.262 6.1.2), and a picture reads only
  its reference frames, so worker threads decode a picture's rows, each into a buffer of its own,
  at most a picture's in hand at once, and the calling thread puts out the frames finished before,
  copies the rows into the frame and conceals what no slice decoded (`mpeg2-decoder.md`).
- **Picture-parallel decoding in a wavefront,** where a codec's pictures predict from earlier
  ones a few rows at a time: H.264's pictures decode one to a worker thread, several at once.
  The calling thread reads the stream, keeps the decoded picture buffer and hands each picture
  out, with the pictures it predicts from, once its last slice is in. A worker publishes a
  picture's macroblock rows as they are finished (deblocked, and the row below deblocked too),
  and a picture predicting from it waits, block by block, only for the rows its vectors reach,
  6-tap filter included, or the row of its co-located block; so a picture starts as soon as its
  references' first rows are done. Pictures go out in decoding order and each waits only for
  earlier ones, so the earliest always runs. Pictures to hand on wait in a queue, in output
  order, until they are finished, so the calling thread rarely waits for one; at most as many
  wait as may be decoding (`h264-cpu-decoder.md`).
  Decided 2027-01-01: an H.264 picture that predicts from no other, every slice of it an I
  slice, may start ahead of its turn, one such picture at a time. It takes several times as long
  as the pictures around it and every picture after it waits for its rows, so started in turn it
  left the other workers idle. The calling thread reads three pictures for each worker and one
  more ahead of the workers, 25 at most, and the first such picture among those waiting goes to
  the next free worker; two workers read one ahead and start none ahead, as it cost them time.
  The others still go in decoding order, so the earliest always runs. No more pictures than
  before are with a worker or done and not yet back with the calling thread: a worker each and
  one more up to eight workers, and the picture ahead counts among them until its turn comes, so
  a decode on up to eight workers holds about the memory it held. Past eight workers they grow
  by one for two workers, 13 for 16: many workers were rarely all busy before, so the old bound
  held more once they were, and with this one 16 workers hold less than they did and less than
  ffmpeg's decoder on the same streams (`docs/benchmarks/2027-01-01-h264-cpu-ahead.md`).
  HEVC's pictures decode as H.264's did before that, a row
  of coding tree blocks published once the deblocking and offset filters are done with its
  lines (`hevc-cpu-decoder.md`).
  AV1's frames go in two steps, as nearly every one starts from the CDFs the frame before it
  ended with: their tiles are read on any threads, a few frames ahead, and each frame is then
  painted a row of superblocks apart from another, by one worker or by several, each waiting
  for the row above and for the lines its vectors reach (`av1-cpu-decoder.md`).
  VP9's frames go in two steps as well, since a frame's symbols depend on those of the frame
  before: the calling thread reads them, a tile column to a thread, or a worker does, a row behind
  the frame before, where all it needs of that is its motion vectors; and another worker
  reconstructs and filters the frame, handing each row of superblocks on once it is final
  (`vp9-cpu-decoder.md`).
  MPEG-4 Part 2's pictures decode as H.264's do, each whole on a worker, which first reads the
  picture and then rebuilds its macroblock rows, handing each on; a B-picture is read once the
  one after it has been, whose vectors it shares (`mpeg4-part2-decoder.md`).
- **B pictures apart from their anchors,** where a codec's pictures are read in one pass with
  no slices to split them: VC-1's anchors (I and P pictures) decode on the calling thread, one
  after another as each predicts from the last, and each B picture, which nothing predicts
  from, decodes whole on a worker while the next anchor does. Frames are shared by reference
  count; a frame a later P picture changes for its own prediction (intensity compensation,
  range reduction) is copied first if a B picture still reads it. Pictures leave in order
  through a queue no longer than the workers can be at (`vc1-cpu-decoder.md`).
- **Frame-parallel encoding,** where a codec's frames are made from their own samples: the AC-3
  and E-AC-3 encoder gathers eight frames' samples for each thread, each worker makes an equal
  run of them, and the calling thread hands the frames out in order (`ac3-encoder.md`). FLAC's
  does the same, but its workers take the next frame as each is ready, as frames differ in what
  they cost, and the calling thread works out the audio's MD5 first (`flac-encoder.md`).

- **Wavefront encoding,** where a picture's parts are searched from finished neighbours: the
  AV1 encoder searches a frame's superblock rows at once, each superblock waiting only for the
  one above and to its right, whose reconstruction and choices are the last it reads of the
  row before, and its tiles' rows besides, which read nothing of each other; then writes its
  tiles in parallel (`av1-encoder.md`). Each row works in a band of its own and the row before
  hands on what the next reads as it finishes it, so each superblock sees exactly what it would
  have seen on one thread. At its fastest preset, whose steps don't need the whole of the step
  before, an inter frame's search, filters and writing run at once as one set of jobs on threads
  started for the frame, each job handed out when what it reads is finished.

Two threads may use one VA-API display at once: `transcode` decodes on one and encodes on another,
and lends the pictures across as surfaces rather than copies (`gpu-vaapi.md`, Decided 2026-12-25).
Surfaces are counted by `Arc`, and a decoder writes only into one it alone holds, so the count is
the whole agreement about who may write. A lock in each surface keeps one thread from waiting for
it while another is submitting a picture that reads it.

How many threads is the host's choice, through `pieria_core::Threads`, beside `Limits`: the
number of threads that decode at once, 1 to 64. With 1, no thread is started and the job runs as
it always has. A host picks one of two counts, or its own:

- **`Threads::default()`, for a host whose own work comes first,** such as an app that plays
  video while it runs jobs: what the processor offers (`std::thread::available_parallelism`), at
  most 4, so a job never takes every core from playback and the screen.
- **`Threads::free()`, for a batch host** such as a library server or the `pieria` command,
  which uses it when `--threads` isn't given: as many threads as the machine has cores free when
  the job starts. On Linux it reads three times, 0.1 ms apart, how many threads are runnable
  (`/proc/loadavg`); if in one read at least none but the caller is, the machine is idle and the
  job gets every core at once, in about a millisecond. Otherwise it reads the processor time in
  `/proc/stat` twice, 50 ms apart, and counts the processors that sat idle, to the nearest whole
  one. Either way the count is at most the machine's cores, not the hardware threads that share
  them (`/sys/devices/system/cpu/cpuN/topology`, or every processor where that can't be read),
  at most what `available_parallelism` offers (which follows the process's affinity and a
  container's quota), and at least 1: an idle machine gives the job every core, a busy one
  fewer, a full one 1. Where there is no `/proc`, it gives what `default()` does, until there is
  a measurement for those systems; MPEG-2 and MPEG-4 Part 2, which have one
  (`docs/benchmarks/2026-12-28-stills-threads.md`), decode on what the processor offers up to 8 there. It reads files, with no `unsafe` code and no crate. The count
  is decided once, at the start: the workers a job starts stay for the job. H.264 decoded on the
  processor doesn't use `free()`: it takes what ffmpeg's H.264 decoder takes, one worker more
  than the processors `available_parallelism` offers, at most 16, and 1 on one processor,
  whatever else the machine is running (`pieria_h264::default_threads`,
  `docs/observations/h264-threads.md`): in `decode`, and in `gpu-decode`, `transcode`,
  `trickplay` and `black-frames` wherever they decode it on the processor (`--api cpu`, or
  `auto` on a machine with no GPU interface); with `--threads` it takes the count given.
  `trickplay`, which decodes keyframes alone, takes at most 3 of them and `black-frames` at most 11, as
  more held memory for little time (`docs/benchmarks/2026-12-28-stills-threads.md`).
  `pieria_hevc::default_threads` gives the same count for HEVC, which ffmpeg's HEVC decoder
  takes too (`docs/observations/hevc-threads.md`), wherever those commands but `decode` decode
  it on the processor (`hevc-cpu-path.md`).
  `pieria_av1dec::default_threads` gives AV1's count by the same rule, but at most 12
  (`av1-cpu-decoder.md`), wherever those same commands decode it on the processor
  (`av1-cpu-path.md`). `pieria_vp9::default_threads` gives VP9's where no GPU decodes it, at
  most 12 (decided 2026-12-29; 8 before), and 8 in `trickplay` and `black-frames`
  (`vp9-cpu-path.md`). `pieria_vp8::default_threads` gives VP8's, always on the processor, at
  most 14 (`vp8-decoder.md`).
  `pieria_av1enc::default_threads` is what `transcode` encodes AV1 on: the processors
  `available_parallelism` offers, at most 12, as the H.264 and H.265 encoders take
  (`docs/benchmarks/2026-12-30-av1-cpu-transcode.md`).

  **Priority is the host's to set,** as only the host knows whether someone is waiting for the
  job. A host runs background jobs (scans, loudness, conversions) at the lowest priority
  (`SCHED_IDLE` on Linux, or `nice -n 19`), and jobs a viewer waits on, such as a remux for
  playback, at normal priority. The kernel then hands the background job only the time nothing
  else wants, all through the job, including work that starts after it. Priority can't keep the
  job's threads from sharing cores, caches and clock speed with other work, which is why
  `free()` counts what's free.

Every thread count gives the same output, bit for bit, as 1 does, and the same
errors at the same places; tests and a fuzz target compare them.

The rules every threaded job follows:

- **Bounded queues.** Work moves between threads through channels of fixed capacity, a few
  items per thread, so memory stays bounded however long the file is; buffers go back to the
  thread that fills them, for reuse.
- **Buffers freed where they were made.** A buffer allocated on one thread and freed on another
  is kept for reuse instead, or copied first so the thread that made it frees it. The static
  Linux build's allocator (musl's) otherwise maps and unmaps memory again and again, and each
  unmapping interrupts every running thread of the job to flush its address translations:
  ALAC's frames, made by the reading thread and freed by the workers, did so 2,500 times in a
  5-minute file and slowed the loudness measurement beside them by about 7 %
  (`docs/benchmarks/2026-12-08-alac-loudness-threads.md`).
- **No thread that only passes blocks on.** A decoder that reads on a thread of its own and
  decodes on workers, as ALAC in MP4 and Matroska does, hands its blocks to the calling thread
  itself. A decoding thread between them would only copy each block again and hold a second
  queue of them.
- **Order kept.** Results reach the caller in the order of the input, whatever order they were
  finished in.
- **One thread decides.** The calling thread takes results in order and is the one that sees
  and reports errors. A worker's result is a proposal: where it might not match what one thread
  would have done (a frame that didn't decode, or a worker that started from a frame that
  didn't), the calling thread decodes that frame itself, as one thread would. Errors therefore
  come out exactly as on one thread, and the first one in order ends the job.
- **Stopping.** When the caller stops (an error, or its callback asks to), the queues close
  and every thread stops at its next hand-over.
- **No panic escapes.** The lints keep panics out of Pieria's code, and every thread is joined
  by hand. A thread that can't be started, or that stops unexpectedly, ends the job with
  `Error::Thread`, never a panic in the host; a frame-parallel decode instead goes on with the
  calling thread decoding the frames that worker would have.

The speed rule (`speed-and-memory.md`) compares wall time and peak memory as before, and reports
the processor time beside them, since threads trade one for the other.

Why: A job on one thread leaves the machine's other cores idle while it waits on reads and
writes. ffmpeg runs its demuxer, decoder and output on separate threads even with `-threads 1`,
and decodes several FLAC frames at once by default, so it finished some jobs sooner than Pieria
while using the same processor time. Threads started per job and joined before returning keep
the job's lifetime what it was, need no shared state between calls, and let a host that runs
many jobs at once turn them off. The cap of 4 in `default()` keeps a single job from taking
every core from an app's playback and screen. Having the calling thread decide, and decode
anything in doubt itself, means threads can change how fast a result comes, never what it is.

Decided 2026-12-08 (owner): the `pieria` command's default count is dynamic instead of a fixed
cap of 4: every core when the machine is otherwise idle, fewer when other jobs are running, with
background jobs at a low priority set by the host. `--threads N` stays an explicit count and
`--threads 1` strictly one thread. The library's `default()` keeps the cap of 4 for apps that
embed Pieria, and `free()` keeps it where it can't measure, until a measurement there says
otherwise. These were measured on an 8-core, 16-thread x86-64 machine, with an x264 encode
running beside Pieria:

- **The load average can't see a job that just started.** One minute's load read 0.90 while
  an encode kept 10.3 processors busy; on a 4-core machine it took 36 s to show two busy loops,
  and still read 0.71 20 s after they stopped.
- **The count of runnable threads is noisy and counts too many** to say how many processors
  are free: 6 to 16 for that encode, 21 to 40 with 15 processors busy. It does tell idle from
  busy at once: every read on the idle machine showed no thread but the reader's, and none
  under that encode showed fewer than 6 others. `free()` therefore uses it to skip the 50 ms
  watch, which otherwise made a silence search on 5 minutes of audio take 72 ms instead of
  23 ms, slower than ffmpeg's 48 ms. It takes the fewest of its three reads: on a 4-core
  desktop, where a system daemon wakes as each program starts, asking every read to be idle
  sent 8 of 40 starts to the watch, and the fewest sent none.
- **CPU pressure (PSI) stays at 0 until the processors are oversubscribed,** so it can't say
  how many are free.
- **Busy processors from `/proc/stat` over 50 ms are accurate:** 9.4 to 11.3 for the 10.3, 15.0
  to 15.2 for 15, and 0.0 to 0.2 when idle.
- **A lower priority helps only when the machine is full.** With three encodes using 14.7 of
  16 processors, a 16-thread conversion slowed them by 20 % at normal priority, 7.5 % at
  `nice 19` and 4.7 % at `SCHED_IDLE` (4 threads at normal priority: 8 %).
- **Fewer threads help when other work leaves processors idle.** One encode used 10.3 of 16.
  The same conversion slowed it by 42 % at 16 threads, whatever the priority, and by 23 % at 4
  threads. Threads on idle processors share cores, caches and clock speed with the encode, and
  no scheduler priority arbitrates those. Counting the free processors keeps the job off them.
- **Loudness stops gaining at 4 threads,** as its measuring on the calling thread bounds it, so
  the command's `loudness` takes at most 4 when `--threads` doesn't say. On the 4-core machine
  ALAC loudness took 1102 ms on 4 threads against 1208 ms on 2 and 1218 ms on 8; FLAC took
  1051 ms on 2, 4 or 8. On the 16-processor machine 2, 4 and 8 threads came within the runs'
  spread (ALAC 348 ms to 352 ms, FLAC 320 ms to 326 ms), and 8 held 14 MiB against 4's 11 MiB.
- **Hardware threads past one per core don't pay.** On the idle machine, 8 threads matched or
  beat 16: the MP3 encode took 538 ms on 8 (2.04 s of processor time) and 675 ms on 16
  (2.77 s); the ALAC encode 149 ms and 159 ms; E-AC-3 133 ms on both; loudness, which gains
  nothing past 2 threads, within the runs' spread. So `free()` stops at the cores.
- **More threads hold more memory, which is bounded to stay under ffmpeg's.** The ALAC
  conversion of a FLAC file first peaked at 19 MiB on 8 threads, past ffmpeg's 18 MiB, as two
  parts grew with the threads. The encoder held 8 frames' samples for each thread; it now holds
  32 frames at most, whatever the threads, which saved 1.4 MiB. The FLAC decoder's jobs, about
  three in hand for each worker, held 64 KiB of frames each; 32 KiB jobs saved 2.1 MiB more.
  It now peaks at 15 MiB, at the same speed on both machines. Smaller hand-over batches from the
  decoding thread saved memory too, but slowed E-AC-3 encoding by 6 % to 10 % on the 4-core
  machine, so they stay at 1 MiB.

Decided 2026-12-14 (owner): H.264 decoded on the processor, given no count, takes one worker more
than `free()` gives where that is 2 to 4, and the count `free()` gives otherwise; other jobs keep
theirs. A picture's worker waits, block by block, for the rows of its references that its
vectors reach, and its core idles meanwhile; a worker more takes that time. Measured on an idle
4-core x86-64 machine with no hardware threads, `pieria decode` medians of five runs taken in
turn, wall time with processor time and peak memory:

| | 4 workers | 5 | 6 | 8 |
|---|---|---|---|---|
| 720p Main CAVLC | 1,098 ms (4,138), 34.0 MiB | 1,081 ms (4,174), 39.6 MiB | 1,086 ms | 1,096 ms |
| 1080p High | 3,598 ms (13,189), 65.4 MiB | 3,429 ms (13,261), 76.1 MiB | 3,408 ms | 3,437 ms |
| 1080i MBAFF | 1,867 ms (6,390), 73.3 MiB | 1,743 ms (6,451), 79.6 MiB | 1,742 ms | 1,743 ms |
| 1080i fields | 1,233 ms (4,760), 52.7 MiB | 1,235 ms (4,796), 57.9 MiB | 1,241 ms | 1,249 ms |

`black-frames --api cpu` over 300 s of 1080p there took 37.1 s on 4 workers and 35.7 s on 5,
with 87 MiB at its peak against 74 MiB, still below ffmpeg's 113 MiB. Six or eight workers gained
nothing more and held more memory. On a 16-core aarch64 machine under other load, 17 workers against 16 came
within the runs' spread (1080p High 360 ms against 365 ms, 1080i MBAFF 220 ms against 221 ms)
and held 5 to 9 MiB more, where MBAFF's peak is already above ffmpeg's, so counts past 4 get no
worker more. Where `free()` can't measure and gives 4, 5 workers decoded 1080p High there in
813 ms against 1,107 ms (`docs/benchmarks/2026-12-14-h264-cpu-workers.md`).

Decided 2026-12-16 (owner): H.264 decoded on the processor, given no count, takes the count
ffmpeg's H.264 decoder takes by default, on every system, in place of the rule of 2026-12-14
above: one worker more than the processors the process may run on, at most 16, and 1 on one
processor. ffmpeg's rule was found by counting its threads while it ran, with the processors it
could use limited by `taskset` (`docs/observations/h264-threads.md`); it doesn't look at the
load, so neither does this count. On an idle 4-core x86-64 machine nothing changes, as `free()`
gave 4 there and the decoder took 5 already. On a 16-core aarch64 machine, where `free()` can't
measure, the decoder took 5 workers against ffmpeg's 16 and now takes 16: wall time at the
defaults went from 2.0 to 2.3 times ffmpeg's to 1.1 to 1.3 times, for more memory (1080i MBAFF
194 MiB against ffmpeg's 165 MiB, the other streams below ffmpeg's).
`pieria decode` at the defaults against ffmpeg's, medians of five runs taken in turn (three on
x86-64), wall time with processor time and peak memory:

| | 720p Main CAVLC | 1080p High | clean 1080p | 1080i MBAFF | 1080i fields |
|---|---|---|---|---|---|
| aarch64, before (5) | 204 ms (980), 38.5 MiB | 798 ms (3,715), 79.7 MiB | 293 ms (1,429), 76.7 MiB | 373 ms (1,604), 80.5 MiB | 233 ms (1,102), 58.6 MiB |
| aarch64, after (16) | 111 ms (1,127), 85.4 MiB | 434 ms (4,236), 174.2 MiB | 190 ms (1,585), 169.8 MiB | 210 ms (1,784), 194.1 MiB | 122 ms (1,268), 120.6 MiB |
| aarch64, ffmpeg | 93 ms (642), 108.3 MiB | 370 ms (3,015), 176.5 MiB | 148 ms (915), 167.3 MiB | 187 ms (981), 165.3 MiB | 103 ms (718), 134.8 MiB |
| x86-64, before (5) | 1,036 ms (4,000), 39.2 MiB | 3,162 ms (12,343), 75.3 MiB | 1,464 ms (5,588), 74.7 MiB | 1,555 ms (5,810), 80.6 MiB | 1,162 ms (4,511), 59.2 MiB |
| x86-64, after (5) | 1,037 ms (4,014), 39.1 MiB | 3,160 ms (12,258), 75.4 MiB | 1,469 ms (5,584), 78.9 MiB | 1,562 ms (5,833), 78.2 MiB | 1,167 ms (4,523), 58.6 MiB |
| x86-64, ffmpeg | 538 ms (1,736), 101.5 MiB | 1,668 ms (5,844), 158.4 MiB | 768 ms (2,608), 155.8 MiB | 783 ms (2,399), 151.7 MiB | 653 ms (2,128), 128.6 MiB |

The aarch64 machine was under other load (load average 13 to 18). With 1, 2, 3 and 4 processors
offered by `taskset` on the x86-64 machine, Pieria now takes 1, 3, 4 and 5 workers, as ffmpeg
does there.

Decided 2026-12-27: `trickplay` and `black-frames`, given no count, decode H.264 on the processor on
at most 4 and 12 threads, not 16. Every thread holds pictures, and there the memory grew past
ffmpeg's in 10 bits with little time won: previews want one picture every few seconds, and a credits
search leaves many out. On a 16-core aarch64 machine, wall time and peak memory on 1080p in 10 bits:

| | before | after | ffmpeg |
|---|---|---|---|
| previews, 30 s | 0.05 s, 127 MiB | 0.05 s, 75 MiB | 0.13 s, 85 MiB |
| previews, 10 min | 0.39 s, 176 MiB | 0.52 s, 78 MiB | 1.79 s, 98 MiB |
| credits, 30 s | 0.19 s, 191 MiB | 0.20 s, 153 MiB | 0.35 s, 176 MiB |
| credits, 10 min | 3.73 s, 179 MiB | 3.94 s, 161 MiB | 6.07 s, 175 MiB |

On a machine with four processors previews go from 5 threads to 4, and nothing else changes.

Date: 2026-12-27
