//! A writer of test streams: frames whose headers a test plans ([`Plan`]) and whose symbols are
//! chosen at random by the reader's own code ([`Crafter`]), so that streams can hold what no encoder
//! at hand writes: vectors far outside the frame, every split, golden and altref frames that point
//! the other way, segments kept from frame to frame, coefficients of every size.

mod bits;
mod plan;
mod tests;

use std::sync::Arc;

pub(crate) use bits::{Rng, Taste, Writer};
pub(crate) use plan::Plan;

use crate::boolean::{Bits, BoolDecoder};
use crate::frame::{Segments, Size};
use crate::header::{Header, State};
use crate::modes::{Modes, Reader};
use crate::tokens::{Coefs, Edge, Tables};

/// A stream being written, frame by frame.
pub(crate) struct Crafter {
    pub(crate) rng: Rng,
    pub(crate) taste: Taste,
    state: State,
    size: Size,
    segments: Arc<Segments>,
    /// The stream so far, a chunk for each frame.
    pub(crate) chunks: Vec<Vec<u8>>,
}

impl Crafter {
    /// A stream to write, its choices following from `seed`.
    pub(crate) fn new(seed: u64) -> Self {
        Self {
            rng: Rng::new(seed),
            taste: Taste::default(),
            state: State::default(),
            size: Size::default(),
            segments: Arc::new(Segments::new(0, 0)),
            chunks: Vec::new(),
        }
    }

    /// What chooses a partition's symbols.
    fn writer(&mut self) -> Writer {
        Writer::new(self.rng.fork(), self.taste)
    }

    /// Writes the frame `plan` describes, its macroblocks chosen at random.
    pub(crate) fn frame(&mut self, plan: &Plan) {
        let mut first = self.writer();
        plan.write(&mut first);
        // The header as a decoder reads it.
        let read = first.clone().finish();
        let mut bits = BoolDecoder::new(&read);
        let h = Header::read(&mut bits, plan.key, plan.version, &mut self.state);
        if plan.key {
            self.size = Size::new(plan.size[0], plan.size[1]);
        }
        let size = self.size;
        if h.segment_probs.is_some() || plan.key {
            self.segments = Arc::new(Segments::new(size.count(), size.mbs[1]));
        }
        let segments = Arc::clone(&self.segments);
        let mut parts: Vec<_> = (0..h.partitions).map(|_| self.writer()).collect();
        let mut reader = Reader::new(&h, size.mbs, &segments);
        let tables = Tables::new(&h.probs.coef);
        let mut above = vec![Edge::default(); size.mbs[0]];
        let mut modes = Modes::default();
        for row in 0..size.mbs[1] {
            reader.begin_row();
            let mut left = Edge::default();
            for (column, above) in above.iter_mut().enumerate() {
                reader.read(&mut first, [column, row], &mut modes);
                let second = modes.second_order();
                if modes.skipped {
                    Coefs::skip((above, &mut left), second);
                } else {
                    let bits = &mut parts[row % h.partitions];
                    let steps = &h.steps[usize::from(modes.segment)];
                    Coefs::default().read(bits, &tables, (above, &mut left), steps, second);
                }
            }
        }
        let first = first.finish();
        let parts: Vec<_> = parts.into_iter().map(Writer::finish).collect();
        let mut chunk = plan.tag(first.len());
        chunk.extend(first);
        for part in &parts[..parts.len() - 1] {
            chunk.extend(&(part.len() as u32).to_le_bytes()[..3]);
        }
        parts.iter().for_each(|part| chunk.extend(part));
        self.chunks.push(chunk);
    }
}
