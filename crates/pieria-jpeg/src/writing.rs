//! Encoding a picture in two passes over its blocks: the first quantizes them and counts the
//! Huffman symbols they need, the tables are made from the counts, and the second quantizes them
//! again and writes the file: SOI, APP0 (JFIF), DQT, SOF0, DHT, SOS, the scan's coded data, EOI
//! (T.81 annex B). Nothing is kept between the passes but the counts, so the memory an encode
//! takes beyond its output doesn't grow with the picture.

use pieria_core::{Error, Limits};

use crate::huffman::{Bits, Counts, Table, category};
use crate::tables::{CHROMA, LUMA, ZIGZAG, scaled};
use crate::{Picture, Settings, invalid};

/// The tables of a colour picture: luma's DC and AC, then chroma's. A greyscale picture uses
/// the first two.
const DC_LUMA: u8 = 0;
const AC_LUMA: u8 = 1;
const DC_CHROMA: u8 = 2;
const AC_CHROMA: u8 = 3;

/// Encodes `picture` as a baseline JPEG file in JFIF, as `settings` say, its output held within
/// `limits`. Refused: a picture with no pixels or planes of the wrong sizes, and a scale of 0.
pub fn encode(
    picture: &Picture<'_>,
    settings: &Settings,
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    picture.check()?;
    if settings.scale == 0 {
        return Err(invalid("a quantization scale of 0"));
    }
    let steps = [
        scaled(&LUMA, settings.scale),
        scaled(&CHROMA, settings.scale),
    ];
    let mut counting = Coder::new(Out::Count(Box::new([[0; 256]; 4])));
    counting.scan(picture, &steps, limits)?;
    let Out::Count(counts) = counting.out else {
        return Err(invalid("a first pass that wrote"));
    };
    let colour = picture.chroma.is_some();
    let tables: Vec<Table> = counts
        .iter()
        .take(if colour { 4 } else { 2 })
        .map(Table::optimal)
        .collect();
    let mut out = Vec::new();
    headers(&mut out, picture, &steps, &tables);
    let mut writing = Coder::new(Out::Write(tables, Bits::after(out)));
    writing.scan(picture, &steps, limits)?;
    let Out::Write(_, mut bits) = writing.out else {
        return Err(invalid("a second pass that counted"));
    };
    bits.pad();
    let mut out = bits.out;
    out.extend_from_slice(&[0xFF, 0xD9]);
    limits.allocation(out.len() as u64, 0)?;
    Ok(out)
}

/// Where a pass's symbols go: counted for each table, or written with the tables made.
enum Out {
    Count(Box<[Counts; 4]>),
    Write(Vec<Table>, Bits),
}

/// One pass over a picture's blocks.
struct Coder {
    out: Out,
    /// Each component's last DC coefficient, which the next is coded against (F.1.2.1).
    previous: [i32; 3],
}

impl Coder {
    fn new(out: Out) -> Self {
        Self {
            out,
            previous: [0; 3],
        }
    }

    /// Codes every block of `picture`.
    fn scan(
        &mut self,
        picture: &Picture<'_>,
        steps: &[[u8; 64]; 2],
        limits: &Limits,
    ) -> Result<(), Error> {
        match picture.chroma {
            Some(chroma) => self.colour(picture, chroma, steps, limits),
            None => self.grey(picture, &steps[0], limits),
        }
    }

    /// Codes the blocks of a 4:2:0 picture, a minimum coded unit at a time: four luma blocks
    /// in a square, left to right and top to bottom, then a Cb and a Cr block (A.2.3).
    fn colour(
        &mut self,
        picture: &Picture<'_>,
        [cb, cr]: [&[u8]; 2],
        steps: &[[u8; 64]; 2],
        limits: &Limits,
    ) -> Result<(), Error> {
        let (w, h) = (usize::from(picture.width), usize::from(picture.height));
        let (cw, ch) = Picture::chroma_size(picture.width, picture.height);
        let luma = Plane::new(picture.luma, w, h);
        let planes = [Plane::new(cb, cw, ch), Plane::new(cr, cw, ch)];
        for my in 0..h.div_ceil(16) {
            for mx in 0..w.div_ceil(16) {
                for (dy, dx) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
                    let block = luma.block(mx * 2 + dx, my * 2 + dy);
                    self.block(0, &block, &steps[0], (DC_LUMA, AC_LUMA));
                }
                for (component, plane) in (1..).zip(&planes) {
                    let block = plane.block(mx, my);
                    self.block(component, &block, &steps[1], (DC_CHROMA, AC_CHROMA));
                }
            }
            self.check(limits)?;
        }
        Ok(())
    }

    /// Codes the blocks of a greyscale picture, left to right and top to bottom (A.2.2).
    fn grey(
        &mut self,
        picture: &Picture<'_>,
        steps: &[u8; 64],
        limits: &Limits,
    ) -> Result<(), Error> {
        let (w, h) = (usize::from(picture.width), usize::from(picture.height));
        let luma = Plane::new(picture.luma, w, h);
        for by in 0..h.div_ceil(8) {
            for bx in 0..w.div_ceil(8) {
                self.block(0, &luma.block(bx, by), steps, (DC_LUMA, AC_LUMA));
            }
            self.check(limits)?;
        }
        Ok(())
    }

    /// Whether the output so far is within `limits`.
    fn check(&self, limits: &Limits) -> Result<(), Error> {
        match &self.out {
            Out::Write(_, bits) => limits.allocation(bits.out.len() as u64, 0).map(|_| ()),
            Out::Count(_) => Ok(()),
        }
    }

    /// Codes one block of `component` (F.1.2): its DC coefficient as the difference from the
    /// last one, then its AC coefficients in zig-zag order as runs of zeros, sixteen at most
    /// (ZRL), each before a coefficient that isn't zero, and an end of block (EOB) where only
    /// zeros are left.
    fn block(
        &mut self,
        component: usize,
        samples: &[u8; 64],
        steps: &[u8; 64],
        (dc, ac): (u8, u8),
    ) {
        let q = crate::dct::quantized(samples, steps);
        let value = |k: u8| i32::from(q.get(usize::from(k)).copied().unwrap_or(0));
        let first = value(0);
        let previous = self.previous.get_mut(component);
        let diff = previous.map_or(first, |p| first - std::mem::replace(p, first));
        let (size, bits) = category(diff);
        self.push(dc, size, size, bits);
        let mut run = 0;
        for &k in ZIGZAG.iter().skip(1) {
            let v = value(k);
            if v == 0 {
                run += 1;
                continue;
            }
            while run > 15 {
                self.push(ac, 0xF0, 0, 0);
                run -= 16;
            }
            let (size, bits) = category(v);
            self.push(ac, (run << 4) | size, size, bits);
            run = 0;
        }
        if run > 0 {
            self.push(ac, 0x00, 0, 0);
        }
    }

    fn push(&mut self, table: u8, symbol: u8, length: u8, bits: u16) {
        match &mut self.out {
            Out::Count(counts) => {
                if let Some(c) = counts
                    .get_mut(usize::from(table))
                    .and_then(|c| c.get_mut(usize::from(symbol)))
                {
                    *c += 1;
                }
            }
            Out::Write(tables, out) => {
                let (code, size) = tables
                    .get(usize::from(table))
                    .map_or((0, 0), |t| t.code(symbol));
                out.put(code, size);
                out.put(bits, length);
            }
        }
    }
}

/// A plane's samples, read in blocks that repeat its last column and row past its edges.
struct Plane<'a> {
    samples: &'a [u8],
    width: usize,
    height: usize,
}

impl<'a> Plane<'a> {
    fn new(samples: &'a [u8], width: usize, height: usize) -> Self {
        Self {
            samples,
            width,
            height,
        }
    }

    /// The 8×8 block `bx` blocks across and `by` down.
    fn block(&self, bx: usize, by: usize) -> [u8; 64] {
        let mut block = [0; 64];
        for (y, row) in block.as_chunks_mut::<8>().0.iter_mut().enumerate() {
            let line = (by * 8 + y).min(self.height.saturating_sub(1)) * self.width;
            let samples = self
                .samples
                .get(line..line + self.width)
                .unwrap_or_default();
            for (x, s) in row.iter_mut().enumerate() {
                let at = (bx * 8 + x).min(self.width.saturating_sub(1));
                *s = samples.get(at).copied().unwrap_or(0);
            }
        }
        block
    }
}

/// Writes the segments before the scan's data: SOI, the JFIF APP0, the quantization tables
/// in zig-zag order, the frame header, the Huffman tables and the scan header.
fn headers(out: &mut Vec<u8>, picture: &Picture<'_>, steps: &[[u8; 64]; 2], tables: &[Table]) {
    out.extend_from_slice(&[0xFF, 0xD8]);
    segment(out, 0xE0, b"JFIF\0\x01\x02\x00\x00\x01\x00\x01\x00\x00");
    let colour = picture.chroma.is_some();
    let mut dqt = Vec::new();
    for (id, table) in steps.iter().enumerate().take(if colour { 2 } else { 1 }) {
        dqt.push(id as u8);
        dqt.extend(
            ZIGZAG
                .iter()
                .map(|&k| table.get(usize::from(k)).copied().unwrap_or(1)),
        );
    }
    segment(out, 0xDB, &dqt);
    let [w, h] = [picture.width.to_be_bytes(), picture.height.to_be_bytes()];
    let mut sof = vec![8, h[0], h[1], w[0], w[1]];
    if colour {
        sof.extend_from_slice(&[3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1]);
    } else {
        sof.extend_from_slice(&[1, 1, 0x11, 0]);
    }
    segment(out, 0xC0, &sof);
    let mut dht = Vec::new();
    // Class 0 (DC) or 1 (AC), and destination 0 (luma) or 1 (chroma).
    for (table, id) in tables.iter().zip([0x00_u8, 0x10, 0x01, 0x11]) {
        dht.push(id);
        dht.extend_from_slice(&table.bits);
        dht.extend_from_slice(&table.values);
    }
    segment(out, 0xC4, &dht);
    let sos: &[u8] = if colour {
        &[3, 1, 0x00, 2, 0x11, 3, 0x11, 0, 63, 0]
    } else {
        &[1, 1, 0x00, 0, 63, 0]
    };
    segment(out, 0xDA, sos);
}

/// A marker segment: `FF marker`, its length (two bytes, counting themselves) and `data`.
fn segment(out: &mut Vec<u8>, marker: u8, data: &[u8]) {
    let length = u16::try_from(data.len() + 2)
        .unwrap_or(u16::MAX)
        .to_be_bytes();
    out.extend_from_slice(&[0xFF, marker, length[0], length[1]]);
    out.extend_from_slice(data);
}

#[cfg(test)]
mod tests;
