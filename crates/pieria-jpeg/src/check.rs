//! A reader of the files [`encode`](crate::encode) writes, for its tests and fuzz target: one
//! baseline frame of one or three components sampled as the encoder samples them, one scan, no
//! restart markers. It decodes as T.81 annex F.2 does and gives each component's samples at
//! its own size. Anything else is refused; it isn't a JPEG decoder for files from elsewhere.

use pieria_core::Error;

use crate::dct::BASIS;
use crate::huffman::Table;
use crate::tables::ZIGZAG;

/// A decoded file: its size and each component's samples, row after row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decoded {
    /// The frame's width.
    pub width: u16,
    /// The frame's height.
    pub height: u16,
    /// Each component's samples: luma at the frame's size, chroma at half of it, rounded up.
    pub planes: Vec<Vec<u8>>,
}

/// The tables and frame read so far.
#[derive(Default)]
struct State {
    quant: [Option<[u8; 64]>; 4],
    /// DC tables, then AC tables, by destination.
    huffman: [[Option<Table>; 4]; 2],
    width: u16,
    height: u16,
    /// Each component's sampling (H, V) and quantization table.
    components: Vec<(u8, u8, u8)>,
}

fn refused(what: &'static str) -> Error {
    Error::Invalid { at: 0, what }
}

/// Decodes `data`, a file the encoder wrote.
pub fn decode(data: &[u8]) -> Result<Decoded, Error> {
    let mut state = State::default();
    if data.get(..2) != Some(&[0xFF, 0xD8]) {
        return Err(refused("no SOI marker"));
    }
    let mut at = 2;
    loop {
        let (Some(&0xFF), Some(&marker)) = (data.get(at), data.get(at + 1)) else {
            return Err(refused("no marker where one should be"));
        };
        let length = data
            .get(at + 2..)
            .and_then(<[u8]>::first_chunk::<2>)
            .map(|&l| usize::from(u16::from_be_bytes(l)))
            .ok_or(refused("a segment cut short"))?;
        let body = data
            .get(at + 4..at + 2 + length)
            .filter(|_| length >= 2)
            .ok_or(refused("a segment cut short"))?;
        at += 2 + length;
        match marker {
            0xE0 | 0xFE => {}
            0xDB => read_quant(&mut state, body)?,
            0xC4 => read_huffman(&mut state, body)?,
            0xC0 => read_frame(&mut state, body)?,
            0xDA => return scan(&state, body, data.get(at..).unwrap_or_default()),
            _ => return Err(refused("a marker the encoder doesn't write")),
        }
    }
}

fn read_quant(state: &mut State, mut body: &[u8]) -> Result<(), Error> {
    while let Some((&id, rest)) = body.split_first() {
        let (table, rest) = rest
            .split_first_chunk::<64>()
            .ok_or(refused("a short DQT"))?;
        let mut natural = [0; 64];
        for (&k, &q) in ZIGZAG.iter().zip(table) {
            if let Some(n) = natural.get_mut(usize::from(k)) {
                *n = q;
            }
        }
        *state
            .quant
            .get_mut(usize::from(id))
            .ok_or(refused("a 16-bit or unknown DQT"))? = Some(natural);
        body = rest;
    }
    Ok(())
}

fn read_huffman(state: &mut State, mut body: &[u8]) -> Result<(), Error> {
    while let Some((&id, rest)) = body.split_first() {
        let (bits, rest) = rest
            .split_first_chunk::<16>()
            .ok_or(refused("a short DHT"))?;
        let n: usize = bits.iter().map(|&b| usize::from(b)).sum();
        let values = rest.get(..n).ok_or(refused("a short DHT"))?.to_vec();
        let slot = state
            .huffman
            .get_mut(usize::from(id >> 4))
            .and_then(|c| c.get_mut(usize::from(id & 0xF)))
            .ok_or(refused("an unknown DHT"))?;
        *slot = Some(Table::new(*bits, values));
        body = rest.get(n..).unwrap_or_default();
    }
    Ok(())
}

fn read_frame(state: &mut State, body: &[u8]) -> Result<(), Error> {
    let [8, h0, h1, w0, w1, n, rest @ ..] = body else {
        return Err(refused("a frame header the encoder doesn't write"));
    };
    state.height = u16::from_be_bytes([*h0, *h1]);
    state.width = u16::from_be_bytes([*w0, *w1]);
    state.components = rest
        .as_chunks::<3>()
        .0
        .iter()
        .map(|&[_, hv, tq]| (hv >> 4, hv & 0xF, tq))
        .collect();
    let colour = [(2, 2), (1, 1), (1, 1)];
    let sampling: Vec<(u8, u8)> = state.components.iter().map(|&(h, v, _)| (h, v)).collect();
    let fits = match n {
        1 => sampling == [(1, 1)],
        3 => sampling == colour,
        _ => false,
    };
    if !fits || state.width == 0 || state.height == 0 {
        return Err(refused("a frame the encoder doesn't write"));
    }
    Ok(())
}

/// The coded bits of a scan, read most significant first, with stuffed zero bytes skipped.
struct Reader<'a> {
    data: &'a [u8],
    at: usize,
    held: u32,
    count: u32,
}

impl Reader<'_> {
    fn bit(&mut self) -> Result<u16, Error> {
        if self.count == 0 {
            let byte = *self
                .data
                .get(self.at)
                .ok_or(refused("coded data cut short"))?;
            self.at += 1;
            if byte == 0xFF {
                if self.data.get(self.at) != Some(&0) {
                    return Err(refused("a marker inside the coded data"));
                }
                self.at += 1;
            }
            self.held = u32::from(byte);
            self.count = 8;
        }
        self.count -= 1;
        Ok(((self.held >> self.count) & 1) as u16)
    }

    fn bits(&mut self, n: u8) -> Result<u16, Error> {
        let mut v = 0;
        for _ in 0..n {
            v = (v << 1) | self.bit()?;
        }
        Ok(v)
    }

    /// The next symbol of `table`, read a bit at a time against each length's codes (F.2.2.3).
    fn symbol(&mut self, table: &Table) -> Result<u8, Error> {
        let (mut code, mut first, mut index) = (0_u32, 0_u32, 0_usize);
        for &count in &table.bits {
            code = (code << 1) | u32::from(self.bit()?);
            let count = u32::from(count);
            if code < first + count {
                let at = index + (code - first) as usize;
                return table.values.get(at).copied().ok_or(refused("a bad code"));
            }
            index += count as usize;
            first = (first + count) << 1;
        }
        Err(refused("a code no table has"))
    }

    /// A coefficient of size category `size` (F.2.2.1's EXTEND).
    fn value(&mut self, size: u8) -> Result<i32, Error> {
        if size == 0 {
            return Ok(0);
        }
        if size > 11 {
            return Err(refused("a coefficient too large"));
        }
        let v = i32::from(self.bits(size)?);
        Ok(if v < 1 << (size - 1) {
            v - (1 << size) + 1
        } else {
            v
        })
    }
}

/// Decodes the scan whose header is `header` from `data`, as the frame read says.
fn scan(state: &State, header: &[u8], data: &[u8]) -> Result<Decoded, Error> {
    let n = state.components.len();
    let selectors: Vec<u8> = header
        .get(1..1 + 2 * n)
        .unwrap_or_default()
        .chunks(2)
        .filter_map(|c| c.get(1).copied())
        .collect();
    if header.first() != Some(&(n as u8)) || selectors.len() != n {
        return Err(refused("a scan header the encoder doesn't write"));
    }
    let (w, h) = (usize::from(state.width), usize::from(state.height));
    let colour = n == 3;
    let sizes: Vec<(usize, usize)> = (0..n)
        .map(|c| {
            if c == 0 {
                (w, h)
            } else {
                (w.div_ceil(2), h.div_ceil(2))
            }
        })
        .collect();
    let mut planes: Vec<Vec<u8>> = sizes.iter().map(|&(pw, ph)| vec![0; pw * ph]).collect();
    let mut reader = Reader {
        data,
        at: 0,
        held: 0,
        count: 0,
    };
    let mut previous = [0_i32; 3];
    let unit = if colour { 16 } else { 8 };
    for my in 0..h.div_ceil(unit) {
        for mx in 0..w.div_ceil(unit) {
            let blocks: &[(usize, usize, usize)] = if colour {
                &[
                    (0, 0, 0),
                    (0, 1, 0),
                    (0, 0, 1),
                    (0, 1, 1),
                    (1, 0, 0),
                    (2, 0, 0),
                ]
            } else {
                &[(0, 0, 0)]
            };
            for &(c, dx, dy) in blocks {
                let scale = if c == 0 && colour { 2 } else { 1 };
                let (bx, by) = (mx * scale + dx, my * scale + dy);
                let tables = (state, selectors.get(c).copied().unwrap_or(0));
                let pred = previous.get_mut(c).ok_or(refused("a component too many"))?;
                let samples = block(&mut reader, tables, c, pred)?;
                let (pw, ph) = sizes.get(c).copied().unwrap_or((0, 0));
                if let Some(plane) = planes.get_mut(c) {
                    place(plane, (pw, ph), (bx, by), &samples);
                }
            }
        }
    }
    let end = data.get(reader.at..reader.at + 2);
    if end != Some(&[0xFF, 0xD9]) {
        return Err(refused("no EOI right after the coded data"));
    }
    Ok(Decoded {
        width: state.width,
        height: state.height,
        planes,
    })
}

/// Decodes one block of component `c` and turns it back into samples (A.3.3's IDCT).
fn block(
    reader: &mut Reader<'_>,
    (state, selector): (&State, u8),
    c: usize,
    previous: &mut i32,
) -> Result<[u8; 64], Error> {
    let table = |class: usize, id: u8| {
        state
            .huffman
            .get(class)
            .and_then(|t| t.get(usize::from(id)))
            .and_then(Option::as_ref)
            .ok_or(refused("a scan naming a table not given"))
    };
    let (dc, ac) = (table(0, selector >> 4)?, table(1, selector & 0xF)?);
    let tq = state.components.get(c).map_or(0, |&(_, _, tq)| tq);
    let quant = state
        .quant
        .get(usize::from(tq))
        .copied()
        .flatten()
        .ok_or(refused("a component naming a table not given"))?;
    let mut coefficients = [0_f32; 64];
    let size = reader.symbol(dc)?;
    *previous += reader.value(size)?;
    let mut k = 1;
    let mut set = |k: usize, v: i32| {
        let natural = usize::from(ZIGZAG.get(k).copied().unwrap_or(0));
        if let (Some(c), Some(&q)) = (coefficients.get_mut(natural), quant.get(natural)) {
            *c = (v * i32::from(q)) as f32;
        }
    };
    set(0, *previous);
    while k < 64 {
        let rs = reader.symbol(ac)?;
        let (run, size) = (usize::from(rs >> 4), rs & 0xF);
        if size == 0 && run != 15 {
            break;
        }
        k += run;
        if k >= 64 {
            return Err(refused("coefficients past the block's end"));
        }
        set(k, reader.value(size)?);
        k += 1;
    }
    Ok(inverse(&coefficients))
}

/// A.3.3's IDCT, shifted back up by 128 and kept within 0 to 255.
fn inverse(coefficients: &[f32; 64]) -> [u8; 64] {
    let basis = &*BASIS;
    let mut out = [0; 64];
    for (y, row) in out.as_chunks_mut::<8>().0.iter_mut().enumerate() {
        for (x, o) in row.iter_mut().enumerate() {
            let mut s = 0.0;
            for (v, line) in coefficients.as_chunks::<8>().0.iter().enumerate() {
                let cy = basis.get(v).and_then(|b| b.get(y)).copied().unwrap_or(0.0);
                for (u, &f) in line.iter().enumerate() {
                    let cx = basis.get(u).and_then(|b| b.get(x)).copied().unwrap_or(0.0);
                    s += cx * cy * f;
                }
            }
            *o = (s + 128.0).round().clamp(0.0, 255.0) as u8;
        }
    }
    out
}

/// Puts a block's samples into its plane, leaving out those past the plane's edges.
fn place(plane: &mut [u8], (pw, ph): (usize, usize), (bx, by): (usize, usize), samples: &[u8; 64]) {
    for (y, row) in samples.as_chunks::<8>().0.iter().enumerate() {
        let py = by * 8 + y;
        if py >= ph {
            break;
        }
        for (x, &s) in row.iter().enumerate() {
            let px = bx * 8 + x;
            if px < pw
                && let Some(p) = plane.get_mut(py * pw + px)
            {
                *p = s;
            }
        }
    }
}
