//! An object's pixels (ETSI EN 300 743, 7.2.5): pixel-data sub-blocks of run-length coded
//! 2-, 4- and 8-bit pixel code strings and map tables, one sub-block a field, or a progressive
//! block of zlib-compressed, PNG-filtered rows (7.2.5.3).

use pieria_bits::BitReader;
use pieria_core::{Error, Limits};

/// The map tables of clause 10, as an object data segment may redefine them: 2-bit codes onto
/// a 4- and an 8-bit table, and 4-bit codes onto an 8-bit one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Maps {
    two_to_four: [u8; 4],
    two_to_eight: [u8; 4],
    four_to_eight: [u8; 16],
}

impl Default for Maps {
    /// Tables 39 to 41.
    fn default() -> Self {
        let mut four_to_eight = [0; 16];
        for (code, entry) in (0_u8..).zip(four_to_eight.iter_mut()) {
            *entry = code << 4 | code;
        }
        Self {
            two_to_four: [0x0, 0x7, 0x8, 0xF],
            two_to_eight: [0x00, 0x77, 0x88, 0xFF],
            four_to_eight,
        }
    }
}

impl Maps {
    /// The entry a `bits`-bit pseudo-colour `code` takes in a region `depth` bits deep: the
    /// code itself at the same depth, through a map table into a deeper one, and by the
    /// reductions of clause 9 into a shallower one.
    fn entry(&self, code: u8, bits: u8, depth: u8) -> u8 {
        let at = usize::from(code);
        match (bits, depth) {
            (2, 4) => self.two_to_four.get(at).copied().unwrap_or(0),
            (2, 8) => self.two_to_eight.get(at).copied().unwrap_or(0),
            (4, 8) => self.four_to_eight.get(at).copied().unwrap_or(0),
            // 9.1 and 9.2: the first bit, then whether any of the next three is set.
            (4, 2) => (code >> 3) << 1 | u8::from(code & 0x7 != 0),
            (8, 2) => (code >> 7) << 1 | u8::from(code & 0x70 != 0),
            // 9.3: the first four bits.
            (8, 4) => code >> 4,
            _ => code,
        }
    }
}

/// One run of an object's pixels: where it starts in the object, how long it is, its
/// pseudo-colour and that colour's bits, and which of the object's map tables were in force.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Run {
    x: u32,
    y: u32,
    len: u32,
    code: u8,
    bits: u8,
    maps: u16,
}

/// An object decoded once, to be painted into every region that lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Drawing {
    /// The runs of pixel code strings, and the map tables they used, in the order the object
    /// set them.
    Runs(Vec<Run>, Vec<Maps>),
    /// A progressive object's 8-bit entries, row by row.
    Bitmap { width: usize, codes: Vec<u8> },
}

/// Where decoded pixel code strings go: straight into a region, for an object placed once, or
/// into a [`Recorder`], for one placed several times.
pub(super) trait Sink {
    /// Takes `len` pixels from (`x`, `y`) in the object of `code`, a `bits`-bit pseudo-colour,
    /// under the map tables `maps`.
    fn run(&mut self, maps: &Maps, x: usize, y: usize, len: usize, code: u8, bits: u8);

    /// Notes that the object's data has changed the map tables to `maps`.
    fn tables(&mut self, maps: &Maps);
}

/// Collects the runs of an object's pixel code strings, up to `cap` of them, with each map
/// table set the object's data puts in force.
pub(super) struct Recorder {
    pub runs: Vec<Run>,
    pub maps: Vec<Maps>,
    pub cap: usize,
    /// Whether runs past the cap, or more map table sets than a run can name, were left out.
    pub overflowed: bool,
}

impl Sink for Recorder {
    fn tables(&mut self, maps: &Maps) {
        self.maps.push(maps.clone());
    }

    /// Records the run under the map tables last put in force.
    fn run(&mut self, _: &Maps, x: usize, y: usize, run: usize, code: u8, bits: u8) {
        let (Ok(x), Ok(y), Ok(len), Ok(index)) = (
            u32::try_from(x),
            u32::try_from(y),
            u32::try_from(run),
            u16::try_from(self.maps.len().saturating_sub(1)),
        ) else {
            self.overflowed = true;
            return;
        };
        if self.runs.len() >= self.cap {
            self.overflowed = true;
            return;
        }
        self.runs.push(Run {
            x,
            y,
            len,
            code,
            bits,
            maps: index,
        });
    }
}

/// Where an object is painted: a region's buffer, its width and height, its depth, and the
/// object's place in it.
pub(super) struct Target<'a> {
    pub pixels: &'a mut [u8],
    pub width: usize,
    pub height: usize,
    pub depth: u8,
    pub x: usize,
    pub y: usize,
    /// Whether CLUT entry 1 leaves the pixel under it unchanged (the non-modifying colour), after
    /// any map table or reduction.
    pub keep_one: bool,
}

impl Target<'_> {
    /// Sets `len` pixels from (`x`, `y`) in the object to `entry`, leaving out any that fall
    /// outside the region.
    fn fill(&mut self, x: usize, y: usize, len: usize, entry: u8) {
        if self.keep_one && entry == 1 {
            return;
        }
        let (Some(row), Some(left)) = (self.y.checked_add(y), self.x.checked_add(x)) else {
            return;
        };
        if row >= self.height || left >= self.width {
            return;
        }
        let right = left.saturating_add(len).min(self.width);
        let start = row.saturating_mul(self.width);
        if let Some(line) = self.pixels.get_mut(start + left..start + right) {
            line.fill(entry);
        }
    }
}

impl Sink for Target<'_> {
    fn tables(&mut self, _: &Maps) {}

    fn run(&mut self, maps: &Maps, x: usize, y: usize, len: usize, code: u8, bits: u8) {
        let entry = maps.entry(code, bits, self.depth);
        self.fill(x, y, len, entry);
    }
}

impl Drawing {
    /// How many runs or rows painting it walks, besides the pixels it writes.
    pub(super) fn items(&self) -> usize {
        match self {
            Self::Runs(runs, _) => runs.len(),
            Self::Bitmap { width, codes } => codes.len().checked_div(*width).unwrap_or(0),
        }
    }

    /// Paints it into a region.
    pub(super) fn paint(&self, target: &mut Target<'_>) {
        match self {
            Self::Runs(runs, maps) => {
                for run in runs {
                    let Some(tables) = maps.get(usize::from(run.maps)) else {
                        continue;
                    };
                    let entry = tables.entry(run.code, run.bits, target.depth);
                    let [x, y, len] = [run.x, run.y, run.len].map(|v| v as usize);
                    target.fill(x, y, len, entry);
                }
            }
            Self::Bitmap { width, codes } => {
                let maps = Maps::default();
                let width = (*width).max(1);
                for (i, &code) in codes.iter().enumerate() {
                    let (x, y) = (i % width, i / width);
                    target.fill(x, y, 1, maps.entry(code, 8, target.depth));
                }
            }
        }
    }
}

/// Draws one field's pixel-data sub-blocks from `data`: lines `first`, `first + 2`… of the
/// object. Map tables the data redefines stay in `maps` for the rest of the object.
pub(super) fn field(target: &mut impl Sink, maps: &mut Maps, data: &[u8], first: usize) {
    let mut bits = BitReader::new(data);
    let (mut x, mut y) = (0_usize, first);
    while let Ok(kind) = bits.read_bits(8) {
        let drawn = match kind {
            0x10 => string(&mut bits, 2, two_bit, target, maps, x, y),
            0x11 => string(&mut bits, 4, four_bit, target, maps, x, y),
            0x12 => eight_bit(&mut bits, data, target, maps, x, y),
            0x20 => table(&mut bits, &mut maps.two_to_four, 4).map(|()| x),
            0x21 => table(&mut bits, &mut maps.two_to_eight, 8).map(|()| x),
            0x22 => table(&mut bits, &mut maps.four_to_eight, 8).map(|()| x),
            0xF0 => {
                y = y.saturating_add(2);
                Ok(0)
            }
            // A reserved data type: nothing after it can be read.
            _ => return,
        };
        match drawn {
            Ok(next) => x = next,
            Err(_) => return,
        }
        if matches!(kind, 0x20..=0x22) {
            target.tables(maps);
        }
        bits.align_to_byte();
    }
}

/// A map table's entries, each `width` bits.
fn table(bits: &mut BitReader<'_>, entries: &mut [u8], width: u32) -> Result<(), Error> {
    for entry in entries {
        *entry = u8::try_from(bits.read_bits(width)?).unwrap_or(0);
    }
    Ok(())
}

/// One code of a pixel code string: a run of pixels of a pseudo-colour, or the string's end.
enum Code {
    Run(usize, u8),
    End,
}

/// Draws a pixel code string of `bits`-bit codes from (`x`, `y`), reading each code with
/// `next`; the x where it ends.
fn string(
    bits: &mut BitReader<'_>,
    depth: u8,
    next: impl Fn(&mut BitReader<'_>) -> Result<Code, Error>,
    target: &mut impl Sink,
    maps: &Maps,
    mut x: usize,
    y: usize,
) -> Result<usize, Error> {
    loop {
        match next(bits)? {
            Code::Run(run, code) => {
                target.run(maps, x, y, run, code, depth);
                x = x.saturating_add(run);
            }
            Code::End => return Ok(x),
        }
    }
}

fn read(bits: &mut BitReader<'_>, n: u32) -> Result<usize, Error> {
    Ok(usize::try_from(bits.read_bits(n)?).unwrap_or(0))
}

fn code(bits: &mut BitReader<'_>, n: u32) -> Result<u8, Error> {
    Ok(u8::try_from(bits.read_bits(n)?).unwrap_or(0))
}

/// A 2-bit code (table 22).
fn two_bit(bits: &mut BitReader<'_>) -> Result<Code, Error> {
    let first = code(bits, 2)?;
    if first != 0 {
        return Ok(Code::Run(1, first));
    }
    if bits.read_bit()? {
        let run = read(bits, 3)? + 3;
        return Ok(Code::Run(run, code(bits, 2)?));
    }
    if bits.read_bit()? {
        return Ok(Code::Run(1, 0));
    }
    Ok(match read(bits, 2)? {
        0 => Code::End,
        1 => Code::Run(2, 0),
        2 => {
            let run = read(bits, 4)? + 12;
            Code::Run(run, code(bits, 2)?)
        }
        _ => {
            let run = read(bits, 8)? + 29;
            Code::Run(run, code(bits, 2)?)
        }
    })
}

/// A 4-bit code (table 24).
fn four_bit(bits: &mut BitReader<'_>) -> Result<Code, Error> {
    let first = code(bits, 4)?;
    if first != 0 {
        return Ok(Code::Run(1, first));
    }
    if !bits.read_bit()? {
        let run = read(bits, 3)?;
        return Ok(if run == 0 {
            Code::End
        } else {
            Code::Run(run + 2, 0)
        });
    }
    if !bits.read_bit()? {
        let run = read(bits, 2)? + 4;
        return Ok(Code::Run(run, code(bits, 4)?));
    }
    Ok(match read(bits, 2)? {
        0 => Code::Run(1, 0),
        1 => Code::Run(2, 0),
        2 => {
            let run = read(bits, 4)? + 9;
            Code::Run(run, code(bits, 4)?)
        }
        _ => {
            let run = read(bits, 8)? + 25;
            Code::Run(run, code(bits, 4)?)
        }
    })
}

/// Draws an 8-bit pixel code string (table 26) from (`x`, `y`); the x where it ends. Its codes
/// are whole bytes from a byte boundary, so they're read as bytes, the common case (ffmpeg's
/// encoder writes nothing else) going faster than bit by bit.
fn eight_bit(
    bits: &mut BitReader<'_>,
    data: &[u8],
    target: &mut impl Sink,
    maps: &Maps,
    mut x: usize,
    y: usize,
) -> Result<usize, Error> {
    let start = usize::try_from(bits.position() / 8).unwrap_or(usize::MAX);
    let codes = data.get(start..).unwrap_or_default();
    let truncated = |i: usize| Error::Truncated {
        at: u64::try_from(start.saturating_add(i)).unwrap_or(u64::MAX),
    };
    let mut i = 0;
    loop {
        let byte = *codes.get(i).ok_or_else(|| truncated(i))?;
        if byte != 0 {
            target.run(maps, x, y, 1, byte, 8);
            x = x.saturating_add(1);
            i += 1;
            continue;
        }
        let flags = *codes.get(i + 1).ok_or_else(|| truncated(i))?;
        let run = usize::from(flags & 0x7F);
        let (code, used) = match (flags & 0x80 != 0, run) {
            (false, 0) => {
                bits.skip_bits(u64::try_from(i + 2).unwrap_or(u64::MAX) * 8)?;
                return Ok(x);
            }
            (false, _) => (0, 2),
            (true, _) => (*codes.get(i + 2).ok_or_else(|| truncated(i))?, 3),
        };
        target.run(maps, x, y, run, code, 8);
        x = x.saturating_add(run);
        i += used;
    }
}

/// Decodes a progressive pixel block (table 27): the bitmap's width and height, the length of
/// the zlib data, then that data: rows of 8-bit entries, each after a PNG filter type byte.
pub(super) fn progressive(data: &[u8], limits: &Limits) -> Result<Drawing, Error> {
    let [w0, w1, h0, h1, l0, l1] = *data.first_chunk::<6>().ok_or(Error::Truncated { at: 0 })?;
    let width = usize::from(u16::from_be_bytes([w0, w1]));
    let height = usize::from(u16::from_be_bytes([h0, h1]));
    let length = usize::from(u16::from_be_bytes([l0, l1]));
    let compressed = data.get(6..6 + length).ok_or(Error::Truncated { at: 6 })?;
    let tight = Limits {
        max_allocation: limits
            .max_allocation
            .min(((width as u64) + 1).saturating_mul(height as u64)),
        ..*limits
    };
    let raw = pieria_inflate::zlib(compressed, &tight)?;
    let mut codes = Vec::with_capacity(raw.len());
    let mut previous = vec![0_u8; width];
    let mut row = vec![0_u8; width];
    for line in raw.chunks(width + 1).take(height) {
        let Some((&filter, bytes)) = line.split_first() else {
            break;
        };
        unfilter(filter, bytes, &previous, &mut row);
        codes.extend_from_slice(&row);
        std::mem::swap(&mut previous, &mut row);
    }
    Ok(Drawing::Bitmap { width, codes })
}

/// Undoes a PNG filter on one row of one-byte pixels, given the row above (W3C PNG, 9.2).
fn unfilter(filter: u8, bytes: &[u8], above: &[u8], out: &mut [u8]) {
    let mut left = 0_u8;
    let mut corner = 0_u8;
    for (i, slot) in out.iter_mut().enumerate() {
        let raw = bytes.get(i).copied().unwrap_or(0);
        let up = above.get(i).copied().unwrap_or(0);
        let predicted = match filter {
            1 => left,
            2 => up,
            3 => u8::try_from((u16::from(left) + u16::from(up)) / 2).unwrap_or(0),
            4 => paeth(left, up, corner),
            _ => 0,
        };
        *slot = raw.wrapping_add(predicted);
        left = *slot;
        corner = up;
    }
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let p = i16::from(a) + i16::from(b) - i16::from(c);
    let (pa, pb, pc) = (
        (p - i16::from(a)).abs(),
        (p - i16::from(b)).abs(),
        (p - i16::from(c)).abs(),
    );
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}
