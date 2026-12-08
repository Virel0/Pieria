Decision: Pieria may run a job on several threads, started with `std::thread::scope` for that
job and joined before the call returns, with no thread-pool crate and no thread left running
afterwards. Threads are used in two ways:

- **Pipelined stages,** as ffmpeg runs its demuxer, decoder and output apart: one thread reads
  (frames from a container, or a file's bytes) while the calling thread does the rest of the
  job, such as a remux's muxing and writing.
- **Frame-parallel decoding,** where a codec's frames decode on their own: worker threads
  decode a share of frames each while the calling thread takes their results in order. FLAC's
  frames are independent outright, as are ALAC's and WavPack's. AC-3's and E-AC-3's frames parse independently (every block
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
- **Frame-parallel encoding,** where a codec's frames are made from their own samples: the AC-3
  and E-AC-3 encoder gathers eight frames' samples for each thread, each worker makes an equal
  run of them, and the calling thread hands the frames out in order (`ac3-encoder.md`).

How many threads is the host's choice, through `pieria_core::Threads`, beside `Limits`: the
number of threads that decode at once, 1 to 64. The default is what the processor offers
(`std::thread::available_parallelism`), at most 4. With 1, no thread is started and the job runs
as it always has. Every thread count gives the same output, bit for bit, as 1 does, and the same
errors at the same places; tests and a fuzz target compare them.

The rules every threaded job follows:

- **Bounded queues.** Work moves between threads through channels of fixed capacity, a few
  items per thread, so memory stays bounded however long the file is; buffers go back to the
  thread that fills them, for reuse.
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
many jobs at once turn them off. The cap of 4 keeps a single job from taking every core of a
large machine. Having the calling thread decide, and decode anything in doubt itself, means
threads can change how fast a result comes, never what it is.

Date: 2026-12-06
