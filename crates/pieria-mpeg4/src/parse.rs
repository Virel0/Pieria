//! Reading a picture's macroblocks: what each is predicted from and its coefficients, without
//! reconstructing any. A picture's bytes need no samples to be read, and nothing of the pictures
//! before it but, for a B-picture, the vectors of the reference frame after it.

use std::sync::Arc;

use pieria_mpeg2::parts::Bits;

use crate::block::{Level, Neighbours};
use crate::frame::{Frame, Lost};
use crate::headers::{Header, Layer, PictureType};
use crate::tables::{MbType, TABLES};

mod between;
mod packet;
mod partitions;

/// Data that can't be read further: a code no table has, a value out of range, or an early end. The
/// macroblocks it leaves unread, up to the next packet, are concealed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Corrupt;

/// A vector, across and down, in half or quarter samples as the layer says.
pub(crate) type Vector = [i16; 2];

/// What a macroblock is made from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Mode {
    Intra,
    /// One vector.
    #[default]
    Whole,
    /// A vector for each luma block.
    Four,
    /// A vector for each field: the first two of the four.
    Field,
    /// The picture's own movement.
    Warp,
}

/// A macroblock as read.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Mb {
    pub(crate) mode: Mode,
    /// Whether it is predicted from the frame before and the one after.
    pub(crate) from: [bool; 2],
    /// Whether the stream says nothing of it but that it is as its prediction.
    pub(crate) skipped: bool,
    /// Whether its luma blocks each hold lines of one field.
    pub(crate) field_blocks: bool,
    pub(crate) quant: u8,
    /// The quantiser before any change the macroblock makes, which says how its DC terms are coded.
    dc_quant: u8,
    /// The packet it is in: neighbours in other packets aren't predicted from.
    packet: u32,
    /// For each direction, the vectors of the luma blocks: the same one four times for
    /// [`Mode::Whole`].
    pub(crate) vectors: [[Vector; 4]; 2],
    /// For [`Mode::Field`] and each direction, whether the top and bottom field are predicted from
    /// the bottom one.
    pub(crate) bottom: [[bool; 2]; 2],
    /// An intra macroblock's DC terms, scaled.
    pub(crate) dc: [i16; 6],
    /// How many of the picture's levels are each block's, from `first` on.
    pub(crate) counts: [u8; 6],
    pub(crate) first: u32,
}

/// A picture's macroblocks, as read.
#[derive(Debug, Default)]
pub(crate) struct Parsed {
    pub(crate) mbs: Vec<Mb>,
    pub(crate) levels: Vec<Level>,
    pub(crate) lost: Lost,
}

/// What a B-picture's vectors are worked out from: the reference frame after it, whose
/// macroblocks' vectors it shares,
/// and the times, in ticks, from the reference frame before it to the one after and to itself.
#[derive(Debug, Clone)]
pub(crate) struct Between {
    pub(crate) next: Arc<Frame>,
    /// Whether the frame after is a P-picture, whose skipped macroblocks are skipped here too.
    pub(crate) next_is_p: bool,
    pub(crate) whole: i32,
    pub(crate) part: i32,
    /// How long a frame lasts, its second field coming half of that after its first.
    pub(crate) frame: i32,
}

/// What reading a picture needs.
#[derive(Debug, Clone)]
pub(crate) struct Job {
    pub(crate) layer: Arc<Layer>,
    pub(crate) header: Header,
    pub(crate) between: Option<Between>,
    /// Where the first macroblock starts in the picture's bytes, in bits.
    pub(crate) start: usize,
}

/// Reads the macroblocks of a picture from `data` into the buffers of `out`, whatever they hold.
pub(crate) fn picture(job: &Job, data: &[u8], mut out: Parsed) -> Parsed {
    let width = (job.layer.sequence.coded_width() / 16) as usize;
    let count = width * (job.layer.sequence.coded_height() / 16) as usize;
    // Every one is read or concealed, and none looked at before that.
    out.mbs.resize(count, Mb::default());
    out.levels.clear();
    out.lost = Lost::default();
    let next = job.between.as_ref().map(|b| b.next.mbs());
    let mut r = Reader {
        job,
        next: next.unwrap_or_default(),
        width,
        quant: job.header.quant,
        range: job.header.range,
        dc_limit: job.header.dc_limit,
        packet: 1,
        last: [[[0; 2]; 2]; 2],
        neighbours: Neighbours::new(width),
        out,
    };
    let mut bits = Bits::new(data);
    bits.skip(job.start as u32);
    r.packets(&mut bits, data);
    r.out
}

/// A picture being read.
pub(crate) struct Reader<'a> {
    job: &'a Job,
    /// The macroblocks of the reference frame after, in a B-picture.
    next: &'a [Mb],
    /// Macroblocks in a row.
    width: usize,
    quant: u8,
    range: [u8; 2],
    dc_limit: u8,
    packet: u32,
    /// In a B-picture, the last vector of each direction and field, which the next is coded from.
    last: [[Vector; 2]; 2],
    neighbours: Neighbours,
    out: Parsed,
}

impl Reader<'_> {
    /// Reads macroblock `at`.
    fn macroblock(&mut self, bits: &mut Bits<'_>, at: usize) -> Result<(), Corrupt> {
        let first = self.out.levels.len();
        let col = at % self.width;
        if col == 0 {
            self.neighbours.next_row();
            self.last = Default::default();
        }
        let mut mb = self.fresh();
        let read = match self.job.header.kind {
            PictureType::B => self.between(bits, at, &mut mb),
            kind => self.forward(bits, at, kind, &mut mb),
        };
        if read.is_err() || bits.overrun() {
            self.out.levels.truncate(first);
            return Err(Corrupt);
        }
        if let Some(m) = self.out.mbs.get_mut(at) {
            *m = mb;
        }
        Ok(())
    }

    /// Reads a macroblock of an I-, P- or S-picture.
    fn forward(
        &mut self,
        bits: &mut Bits<'_>,
        at: usize,
        kind: PictureType,
        mb: &mut Mb,
    ) -> Result<(), Corrupt> {
        let moving = kind != PictureType::I;
        let Some((mb_type, chroma)) = self.mb_type(bits, moving)? else {
            self.skip(mb, at, kind);
            return Ok(());
        };
        let (intra, change) = match mb_type {
            MbType::Intra(change) => (true, change),
            MbType::Inter(change) => (false, change),
            _ => (false, false),
        };
        let warped = kind == PictureType::S && matches!(mb_type, MbType::Inter(_)) && bits.bit();
        let predict = intra && bits.bit();
        let luma = TABLES.pattern.read(bits).ok_or(Corrupt)?;
        let pattern = if intra { luma } else { 15 - luma } << 2 | chroma;
        if change {
            self.change_quant(bits, mb);
        }
        let interlaced = self.job.layer.sequence.interlaced;
        if interlaced && (intra || pattern != 0) {
            mb.field_blocks = bits.bit();
        }
        if intra {
            mb.mode = Mode::Intra;
            return self.intra_blocks(bits, at % self.width, (predict, pattern), None, mb);
        }
        mb.from = [true, false];
        if warped {
            self.warped(mb, at);
        } else if mb_type == MbType::Inter4 {
            mb.mode = Mode::Four;
            self.four(bits, at, mb)?;
        } else if interlaced && bits.bit() {
            mb.mode = Mode::Field;
            mb.bottom = [[bits.bit(), bits.bit()], [false; 2]];
            self.fields(bits, at, mb)?;
        } else {
            let v = self.vector(bits, self.predictor(at, 0, mb), 0)?;
            mb.vectors = [[v; 4], [[0; 2]; 4]];
        }
        self.inter_blocks(bits, pattern, mb)
    }

    /// A macroblock with what it takes from those before it.
    fn fresh(&self) -> Mb {
        Mb {
            quant: self.quant,
            dc_quant: self.quant,
            packet: self.packet,
            first: self.out.levels.len() as u32,
            ..Mb::default()
        }
    }

    /// Reads a macroblock's type and which of its chroma blocks have coefficients, past any stuffing;
    /// `None` where a `moving` picture's says nothing more of it.
    fn mb_type(&self, bits: &mut Bits<'_>, moving: bool) -> Result<Option<(MbType, u8)>, Corrupt> {
        let [intra, inter] = [&TABLES.intra_type, &TABLES.inter_type];
        loop {
            if moving && bits.bit() {
                return Ok(None);
            }
            let found = if moving { inter } else { intra }
                .read(bits)
                .ok_or(Corrupt)?;
            if found.0 != MbType::Stuffing {
                return Ok(Some(found));
            }
            if bits.overrun() {
                return Err(Corrupt);
            }
        }
    }

    /// Makes `mb` one the stream says nothing of: as the frame before it is, moved with the picture
    /// where that moves.
    fn skip(&self, mb: &mut Mb, at: usize, kind: PictureType) {
        mb.skipped = true;
        mb.from = [true, false];
        if kind == PictureType::S {
            self.warped(mb, at);
        }
    }

    /// Makes `mb` one that moves with the picture.
    fn warped(&self, mb: &mut Mb, at: usize) {
        mb.mode = Mode::Warp;
        if let Some(w) = &self.job.header.warp {
            let v = w.mean(
                at % self.width,
                at / self.width,
                self.job.layer.quarter,
                self.range[0],
            );
            mb.vectors = [[v; 4], [[0; 2]; 4]];
        }
    }

    /// The change of quantiser after a macroblock's type, as H.263's Table 13 has it.
    fn change_quant(&mut self, bits: &mut Bits<'_>, mb: &mut Mb) {
        let q = i32::from(self.quant)
            + match bits.read(2) {
                0 => -1,
                1 => -2,
                2 => 1,
                _ => 2,
            };
        self.quant = q.clamp(1, 31) as u8;
        mb.quant = self.quant;
    }

    /// The four vectors of a macroblock, each coded from its neighbours.
    fn four(&mut self, bits: &mut Bits<'_>, at: usize, mb: &mut Mb) -> Result<(), Corrupt> {
        for n in 0..4 {
            let v = self.vector(bits, self.predictor(at, n, mb), 0)?;
            if let [Some(of), _] = mb.vectors.each_mut().map(|v| v.get_mut(n)) {
                *of = v;
            }
        }
        Ok(())
    }

    /// The vectors of a macroblock's two fields, both coded from what one vector would be; down, in
    /// lines of a field.
    fn fields(&mut self, bits: &mut Bits<'_>, at: usize, mb: &mut Mb) -> Result<(), Corrupt> {
        let [x, y] = self.predictor(at, 0, mb);
        let predictor = [x, y / 2];
        let top = self.vector(bits, predictor, 0)?;
        let bottom = self.vector(bits, predictor, 0)?;
        mb.vectors = [[top, bottom, top, bottom], [[0; 2]; 4]];
        Ok(())
    }

    /// Reads a vector of direction `way`, coded from `predictor`.
    fn vector(
        &self,
        bits: &mut Bits<'_>,
        predictor: Vector,
        way: usize,
    ) -> Result<Vector, Corrupt> {
        let range = self.range.get(way).copied().unwrap_or(1);
        let mut v = predictor;
        for v in &mut v {
            *v = component(bits, *v, range)?;
        }
        Ok(v)
    }

    /// What the vector of block `n` of macroblock `at` is coded from: the middle one, across and
    /// down, of its neighbours' to the left, above, and above to the right.
    fn predictor(&self, at: usize, n: usize, mb: &Mb) -> Vector {
        let col = at % self.width;
        let near = |left: bool, up: bool, right: bool, block: usize| {
            let there = (!left || col > 0) && (!right || col + 1 < self.width);
            let from = (at + usize::from(right))
                .checked_sub(usize::from(left) + if up { self.width } else { 0 });
            let m = from.filter(|_| there).and_then(|i| self.out.mbs.get(i))?;
            (m.packet == self.packet).then(|| m.moved(block))
        };
        let own = |block| Some(mb.moved(block));
        let [a, b, c] = match n {
            0 => [
                near(true, false, false, 1),
                near(false, true, false, 2),
                near(false, true, true, 2),
            ],
            1 => [
                own(0),
                near(false, true, false, 3),
                near(false, true, true, 2),
            ],
            2 => [near(true, false, false, 3), own(0), own(1)],
            _ => [own(2), own(0), own(1)],
        };
        match (a, b, c) {
            (None, None, None) => [0; 2],
            // Where only one is there, the others are taken to be the same.
            (Some(v), None, None) | (None, Some(v), None) | (None, None, Some(v)) => v,
            _ => {
                let [a, b, c] = [a, b, c].map(Option::unwrap_or_default);
                [middle(a[0], b[0], c[0]), middle(a[1], b[1], c[1])]
            }
        }
    }
}

impl Mb {
    /// The vector neighbours are coded from: of luma block `n`, or the mean of the fields'.
    fn moved(&self, n: usize) -> Vector {
        let [v, _] = &self.vectors;
        match self.mode {
            Mode::Intra => [0; 2],
            Mode::Field => {
                let mean = |a: i16, b: i16| halve(i32::from(a) + i32::from(b)) as i16;
                // Down, a field's lines are two of the frame's apart.
                [mean(v[0][0], v[1][0]), v[0][1] + v[1][1]]
            }
            _ => v.get(n).copied().unwrap_or_default(),
        }
    }
}

/// Half of `sum`, an odd one's half taken away from it.
fn halve(sum: i32) -> i32 {
    (sum >> 1) | (sum & 1)
}

fn middle(a: i16, b: i16, c: i16) -> i16 {
    a.max(b).min(a.min(b).max(c))
}

/// Reads one component of a vector: a difference from `predictor`, whose lowest `range - 1` bits
/// follow its code; the sum wraps round within the range.
fn component(bits: &mut Bits<'_>, predictor: i16, range: u8) -> Result<i16, Corrupt> {
    let code = i32::from(TABLES.vector.read(bits).ok_or(Corrupt)?);
    let more = u32::from(range.clamp(1, 7)) - 1;
    let mut size = code.abs();
    if more > 0 && code != 0 {
        size = ((size - 1) << more) + bits.read(more) as i32 + 1;
    }
    let v = i32::from(predictor) + if code < 0 { -size } else { size };
    let half = 32 << more;
    // Twice the half is a power of two.
    Ok((((v + half) & (2 * half - 1)) - half) as i16)
}
