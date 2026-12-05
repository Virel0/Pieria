//! Decoding many packets at once: each packet's windowed block depends only on the packet, so
//! the batch is split among threads for that, and the blocks are overlapped in order after.

use pieria_core::Error;
use pieria_core::audio::FloatBlock;

use super::{Decoder, Worker};

impl Decoder {
    /// Decodes `packets` in order, as [`Decoder::decode`] would one at a time, and gives all
    /// their samples as one block; [`Decoder::batch_results`] says what each packet gave. The
    /// packets' blocks are decoded on up to [`Decoder::set_threads`] threads; a batch's blocks
    /// are held at once, so its size counts against the limits.
    pub fn decode_batch(&mut self, packets: &[&[u8]]) -> Result<FloatBlock<'_>, Error> {
        let channels = self.codec.channels;
        let longest = (channels * self.codec.sizes[1] * 4) as u64;
        self.limits
            .allocation(longest.saturating_mul(packets.len() as u64), 0)?;
        let threads = self.threads.min(packets.len()).max(1);
        while self.workers.len() < threads {
            self.workers.push(Worker::new(&self.codec));
        }
        self.blocks.resize_with(packets.len().max(1), Vec::new);
        self.results.clear();
        self.results.resize_with(packets.len(), || Ok(0));
        let per = packets.len().div_ceil(threads).max(1);
        let codec = &self.codec;
        let jobs = packets
            .chunks(per)
            .zip(self.blocks.chunks_mut(per))
            .zip(self.results.chunks_mut(per))
            .zip(self.workers.iter_mut());
        std::thread::scope(|scope| {
            for (((packets, blocks), results), worker) in jobs {
                let job = move || {
                    for ((packet, block), result) in packets.iter().zip(blocks).zip(results) {
                        *result = worker.windowed(codec, packet, block);
                    }
                };
                if threads == 1 {
                    job();
                } else {
                    scope.spawn(job);
                }
            }
        });
        // How many samples each packet finishes, from its block size and the one before.
        let mut previous = self.last;
        let mut total = 0;
        let mut finished = Vec::with_capacity(packets.len());
        for result in &mut self.results {
            if let Ok(n) = result {
                let len = previous.map_or(0, |p| p / 4 + *n / 4);
                finished.push(Some((*n, previous)));
                previous = Some(*n);
                total += len;
                *result = Ok(len);
            } else {
                finished.push(None);
            }
        }
        let mut out = std::mem::take(&mut self.out);
        out.clear();
        out.resize(channels * total, 0.0);
        let mut at = 0;
        for (i, done) in finished.into_iter().enumerate() {
            let Some((n, before)) = done else {
                continue;
            };
            self.overlap_into(n, before, i, total, &mut out, at);
            at += before.map_or(0, |p| p / 4 + n / 4);
        }
        self.last = previous;
        self.out = out;
        self.len = total;
        Ok(self.block())
    }

    /// What each packet of the last batch gave: how many samples per channel, in order, or why
    /// it was refused.
    pub fn batch_results(&self) -> &[Result<usize, Error>] {
        &self.results
    }
}
