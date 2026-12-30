//! A B-picture's macroblocks: predicted from the reference frame before, the one after, or both, by
//! vectors of their own or by those of the frame after.

use pieria_mpeg2::parts::Bits;

use super::{Corrupt, Mb, Mode, Reader, Vector};

impl Reader<'_> {
    /// Reads macroblock `at` of a B-picture.
    pub(super) fn between(
        &mut self,
        bits: &mut Bits<'_>,
        at: usize,
        mb: &mut Mb,
    ) -> Result<(), Corrupt> {
        let between = self.job.between.as_ref().ok_or(Corrupt)?;
        let next = self.next.get(at).ok_or(Corrupt)?;
        if between.next_is_p && next.skipped {
            mb.from = [true, false];
            mb.skipped = true;
            return Ok(());
        }
        if bits.bit() {
            return self.direct(at, [0; 2], mb);
        }
        let coded = !bits.bit();
        let kind = match (bits.bit(), bits.peek(3)) {
            (true, _) => None,
            (_, 4..) => {
                bits.skip(1);
                Some([true, true])
            }
            (_, 2 | 3) => {
                bits.skip(2);
                Some([false, true])
            }
            (_, 1) => {
                bits.skip(3);
                Some([true, false])
            }
            _ => return Err(Corrupt),
        };
        let pattern = if coded { bits.read(6) as u8 } else { 0 };
        if kind.is_some() && pattern != 0 && bits.bit() {
            let q = i32::from(self.quant) + if bits.bit() { 2 } else { -2 };
            self.quant = q.clamp(1, 31) as u8;
            mb.quant = self.quant;
        }
        let interlaced = self.job.layer.sequence.interlaced;
        if interlaced && pattern != 0 {
            mb.field_blocks = bits.bit();
        }
        if let Some(from) = kind {
            mb.from = from;
            let field = interlaced && bits.bit();
            self.vectors(bits, field, mb)?;
        } else {
            let difference = self.difference(bits)?;
            self.direct(at, difference, mb)?;
        }
        self.inter_blocks(bits, pattern, mb)
    }

    /// The change a direct macroblock's vectors come with, always in the smallest range.
    fn difference(&self, bits: &mut Bits<'_>) -> Result<Vector, Corrupt> {
        Ok([super::component(bits, 0, 1)?, super::component(bits, 0, 1)?])
    }

    /// Reads the vectors of the directions `mb` is predicted from, one for each `field` or one for
    /// both, each coded from the last of its direction.
    fn vectors(&mut self, bits: &mut Bits<'_>, field: bool, mb: &mut Mb) -> Result<(), Corrupt> {
        if field {
            mb.mode = Mode::Field;
            for (bottom, from) in mb.bottom.iter_mut().zip(mb.from) {
                if from {
                    *bottom = [bits.bit(), bits.bit()];
                }
            }
        }
        for way in 0..2 {
            if !mb.from.get(way).is_some_and(|f| *f) {
                continue;
            }
            let last = self.last.get(way).copied().unwrap_or_default();
            let read = if field {
                let [mut top, mut bottom] = last;
                (top[1], bottom[1]) = (top[1] / 2, bottom[1] / 2);
                let (t, b) = (
                    self.vector(bits, top, way)?,
                    self.vector(bits, bottom, way)?,
                );
                let whole = |v: Vector| [v[0], v[1].saturating_mul(2)];
                self.keep(way, [whole(t), whole(b)]);
                [t, b, t, b]
            } else {
                let v = self.vector(bits, last[0], way)?;
                self.keep(way, [v; 2]);
                [v; 4]
            };
            if let Some(v) = mb.vectors.get_mut(way) {
                *v = read;
            }
        }
        Ok(())
    }

    fn keep(&mut self, way: usize, vectors: [Vector; 2]) {
        if let Some(l) = self.last.get_mut(way) {
            *l = vectors;
        }
    }

    /// Works out the vectors of the direct macroblock `at`: those of the same place in the reference
    /// frame after, shared out by how far this picture is between the two, plus `difference`.
    fn direct(&self, at: usize, difference: Vector, mb: &mut Mb) -> Result<(), Corrupt> {
        let between = self.job.between.as_ref().ok_or(Corrupt)?;
        let next = self.next.get(at).ok_or(Corrupt)?;
        let (whole, part) = (between.whole, between.part);
        if whole <= 0 {
            return Err(Corrupt);
        }
        mb.from = [true, true];
        if next.mode == Mode::Field {
            return self.direct_fields(next, difference, mb);
        }
        let [forward, backward] = &mut mb.vectors;
        let [moved, _] = &next.vectors;
        if next.mode != Mode::Four {
            let v = match next.mode {
                Mode::Intra => [0; 2],
                _ => moved[0],
            };
            let [f, b] = shared_out(v, difference, part, whole);
            (*forward, *backward) = ([f; 4], [b; 4]);
            // Four blocks that move alike are as one in half samples, chroma too; the
            // quarter-sample filter sees no further than the block it is for.
            mb.mode = if self.job.layer.quarter {
                Mode::Four
            } else {
                Mode::Whole
            };
            return Ok(());
        }
        mb.mode = Mode::Four;
        let mut moved = *moved;
        if self.right_is_apart(at, next) {
            moved[3] = [0; 2];
        }
        for ((f, b), v) in forward.iter_mut().zip(backward).zip(&moved) {
            [*f, *b] = shared_out(*v, difference, part, whole);
        }
        Ok(())
    }

    /// Whether the macroblock to the right of `at` in the reference frame after, in which `next` is
    /// at `at`, is in another packet and has four vectors. ffmpeg's encoder and decoder then take 0
    /// for the fourth of `next`'s (`docs/observations/mpeg4-part2.md`).
    fn right_is_apart(&self, at: usize, next: &Mb) -> bool {
        let right = self
            .next
            .get(at + 1)
            .filter(|_| !(at + 1).is_multiple_of(self.width));
        right.is_some_and(|r| r.mode == Mode::Four && r.packet != next.packet)
    }

    /// The same where `next` has a vector for each field: each is shared out by the time from the
    /// field it comes from to its own.
    fn direct_fields(&self, next: &Mb, difference: Vector, mb: &mut Mb) -> Result<(), Corrupt> {
        let between = self.job.between.as_ref().ok_or(Corrupt)?;
        mb.mode = Mode::Field;
        mb.bottom = [next.bottom[0], [false, true]];
        let later = if self.job.header.top_field_first {
            between.frame
        } else {
            -between.frame
        };
        let [forward, backward] = &mut mb.vectors;
        let [moved, _] = &next.vectors;
        for (n, (f, b)) in forward.iter_mut().zip(backward).enumerate() {
            let field = n % 2;
            let v = moved.get(field).copied().unwrap_or_default();
            let from = next.bottom[0].get(field).copied().unwrap_or(false);
            // In half ticks: how much later the field is shown than the one it comes from, besides
            // the frames' own times.
            let apart = (field as i32 - i32::from(from)) * later;
            let (whole, part) = (2 * between.whole + apart, 2 * between.part + apart);
            if whole <= 0 {
                return Err(Corrupt);
            }
            [*f, *b] = shared_out(v, difference, part, whole);
        }
        Ok(())
    }
}

/// The vectors to the frame before and the one after that `v`, from one to the other over `whole`,
/// gives a block `part` of the way, the first changed by `difference`.
fn shared_out(v: Vector, difference: Vector, part: i32, whole: i32) -> [Vector; 2] {
    let mut shared = [[0; 2]; 2];
    let [forward, backward] = &mut shared;
    for ((f, b), (v, d)) in forward
        .iter_mut()
        .zip(backward)
        .zip(v.into_iter().zip(difference))
    {
        let (v, d) = (i32::from(v), i32::from(d));
        let to = part * v / whole + d;
        *f = to as i16;
        *b = if d == 0 {
            (part - whole) * v / whole
        } else {
            to - v
        } as i16;
    }
    shared
}
