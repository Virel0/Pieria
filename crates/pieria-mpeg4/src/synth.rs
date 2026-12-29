//! A writer of MPEG-4 Part 2 test streams that hold what encoders seldom write together: every
//! kind of macroblock, vector and global motion, chosen at random from a seed. Their blocks hold
//! only DC terms that every exact inverse DCT gives the same samples for, so any decoder's output
//! can be compared bit for bit; the tests compare this crate's with ffmpeg's, recorded by
//! `tests/files/make.sh`.

use crate::tables::{
    CHROMA_SIZE, INTER_TYPE, INTRA_TYPE, LUMA_SIZE, MbType, PATTERN, VECTOR, coefs,
};

/// Bits written most significant first.
#[derive(Default)]
struct Writer {
    data: Vec<u8>,
    bits: usize,
}

impl Writer {
    fn put(&mut self, n: u32, v: u32) {
        for i in (0..n).rev() {
            if self.bits.is_multiple_of(8) {
                self.data.push(0);
            }
            if (v >> i) & 1 == 1 {
                *self.data.last_mut().unwrap() |= 0x80 >> (self.bits % 8);
            }
            self.bits += 1;
        }
    }

    fn flag(&mut self, v: bool) {
        self.put(1, v.into());
    }

    /// A code as the tables print it.
    fn code(&mut self, code: &str) {
        for b in code.bytes().filter(|b| *b != b' ') {
            self.flag(b == b'1');
        }
    }

    /// `v` as DC differences and movements write it, in `n` bits: negative ones less one.
    fn signed(&mut self, n: u32, v: i32) {
        self.put(n, if v < 0 { v + (1 << n) - 1 } else { v } as u32);
    }

    /// Ends the unit before and starts the unit `value`.
    fn start(&mut self, value: u8) {
        if !self.data.is_empty() {
            self.end();
        }
        self.put(32, 0x100 | u32::from(value));
    }

    /// Ends a unit: a 0, then 1s to the byte's end.
    fn end(&mut self) {
        self.flag(false);
        while !self.bits.is_multiple_of(8) {
            self.flag(true);
        }
    }
}

/// The code of `value` in `table`.
fn code_of<T: PartialEq + Copy>(table: &[(&'static str, T)], value: T) -> &'static str {
    table.iter().find(|c| c.1 == value).map(|c| c.0).unwrap()
}

/// How many bits `v` takes.
fn size(v: i32) -> u32 {
    32 - v.unsigned_abs().leading_zeros()
}

/// A small linear congruential generator.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u32) -> u32 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) % u64::from(n)) as u32
    }

    /// True `n` times of 10.
    fn often(&mut self, n: u32) -> bool {
        self.below(10) < n
    }

    fn within(&mut self, most: i32) -> i32 {
        self.below(2 * most as u32 + 1) as i32 - most
    }
}

/// What a stream uses.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Tools {
    pub(crate) size: (u32, u32),
    pub(crate) quarter: bool,
    pub(crate) interlaced: bool,
    /// Whether two B-pictures come between other pictures.
    pub(crate) b: bool,
    /// Whether pictures come in packets, some repeating the picture's header, and with every quantiser,
    /// changed within them, and every quantiser from which DC terms aren't coded apart. Their DC terms
    /// can lie half way between two samples.
    pub(crate) packets: bool,
    /// Whether the header promises frames of 1 tick, though they come every 2.
    pub(crate) promise: bool,
    /// Global motion: how many points give it, and their precision's code.
    pub(crate) sprite: Option<(u32, u32)>,
}

/// The stream being written.
struct Stream {
    w: Writer,
    r: Rng,
    tools: Tools,
    /// Which macroblocks the last picture that wasn't a B-picture skipped, those at rest.
    skipped: Vec<bool>,
    /// The quantiser, and the bits that say from which one DC terms aren't coded apart.
    quant: u32,
    limit: u32,
}

/// The kinds of picture, by their code.
const I: u32 = 0;
const P: u32 = 1;
const B: u32 = 2;
const S: u32 = 3;

/// A stream of `tools` from `seed`: an I-picture and five groups of a P- or S-picture and, with B-pictures,
/// two of those.
pub(crate) fn stream(tools: Tools, seed: u64) -> Vec<u8> {
    let mut s = Stream {
        w: Writer::default(),
        r: Rng(seed),
        tools,
        skipped: Vec::new(),
        quant: 0,
        limit: 0,
    };
    s.layer();
    let mut time = 1;
    s.picture(I, time);
    for _ in 0..5 {
        let between = if tools.b { 2 } else { 0 };
        let kind = if tools.sprite.is_some() && s.r.often(7) {
            S
        } else {
            P
        };
        s.picture(kind, time + between + 1);
        for i in 1..=between {
            s.picture(B, time + i);
        }
        time += between + 1;
    }
    s.w.end();
    s.w.data
}

impl Stream {
    /// The layer header: version 2 of the object type that has every tool here, 8000 ticks a second.
    fn layer(&mut self) {
        let (w, t) = (&mut self.w, self.tools);
        w.start(0x20);
        w.put(9, 17);
        w.flag(true);
        w.put(7, 2 << 3 | 1);
        w.put(4, 1);
        // Control parameters: 4:2:0, whether no B-pictures come, no buffer.
        w.put(5, 0b1_01_00 | u32::from(!t.b) << 1);
        // Rectangular; the ticks and no fixed length; the size.
        w.put(2, 0);
        w.put(18, 1 << 17 | 8000 << 1 | 1);
        w.flag(t.promise);
        if t.promise {
            w.put(13, 1);
        }
        w.flag(true);
        w.put(14, t.size.0 << 1 | 1);
        w.put(14, t.size.1 << 1 | 1);
        w.flag(t.interlaced);
        w.flag(true);
        match t.sprite {
            None => w.put(2, 0),
            Some((points, accuracy)) => {
                w.put(2, 2);
                w.put(6, points);
                w.put(2, accuracy);
                w.flag(false);
            }
        }
        // 8 bits, H.263's scaling; the vectors' precision; no complexity estimates; whether there are
        // no packets; no parts, later tools or layers.
        w.put(2, 0);
        w.flag(t.quarter);
        w.put(6, 0b10_0000 | u32::from(!t.packets) << 4);
    }

    fn picture(&mut self, kind: u32, time: u32) {
        let count = self.tools.size.0.div_ceil(16) * self.tools.size.1.div_ceil(16);
        self.w.start(0xB6);
        self.w.put(2, kind);
        self.w.put(2, 0b01);
        self.time(time);
        // Has data, unlike an empty one.
        self.w.put(1, 1);
        if kind == P || kind == S {
            let down = self.r.often(5);
            self.w.flag(down);
        }
        self.limit = if self.tools.packets {
            self.r.below(8)
        } else {
            0
        };
        self.w.put(3, self.limit);
        if self.tools.interlaced {
            let top_first = self.r.often(5);
            self.w.flag(top_first);
            self.w.flag(false);
        }
        if let (S, Some((points, _))) = (kind, self.tools.sprite) {
            for _ in 0..2 * points {
                let v = self.r.within(30);
                self.movement(v);
            }
        }
        // A quantiser at which DC terms are eight times their level, and inter ones odd.
        self.quant = match self.tools.packets {
            true => 1 + self.r.below(31),
            false => 1 + 2 * self.r.below(2),
        };
        self.w.put(5, self.quant);
        let ranges = [1 + self.r.below(3), 1 + self.r.below(3)];
        let given = match kind {
            I => 0,
            B => 2,
            _ => 1,
        };
        for &r in &ranges[..given] {
            self.w.put(3, r);
        }
        let before = std::mem::take(&mut self.skipped);
        for at in 0..count as usize {
            let unsaid = kind == B && before.get(at) == Some(&true);
            if self.tools.packets && at > 0 && !unsaid && self.r.often(2) {
                self.packet((at as u32, count), (kind, time), &ranges[..given]);
            }
            match kind {
                B if unsaid => {}
                B => self.bidirectional(ranges),
                I => self.intra(false),
                _ => {
                    let skip = self.between(kind, ranges[0]);
                    self.skipped.push(skip && kind == P);
                }
            }
        }
        if kind == B {
            self.skipped = before;
        }
    }

    /// A picture's ticks, and a one.
    fn time(&mut self, time: u32) {
        let ticks = time << u32::from(self.tools.promise);
        self.w.put(14, ticks << 1 | 1);
    }

    /// Starts a packet at macroblock `at` of `count`, in a picture of `kind` at `time`.
    fn packet(&mut self, (at, count): (u32, u32), (kind, time): (u32, u32), ranges: &[u32]) {
        self.w.end();
        let range = ranges.iter().copied().max().unwrap_or(1);
        let zeros = 15 + if kind == B { range.max(2) } else { range };
        self.w.put(zeros + 1, 1);
        self.w.put(32 - (count - 1).leading_zeros(), at);
        self.quant = 1 + self.r.below(31);
        self.w.put(5, self.quant);
        let again = self.r.often(5);
        self.w.flag(again);
        if again {
            self.w.put(2, 0b01);
            self.time(time);
            self.w.put(2, kind);
            self.w.put(3, self.limit);
            for &r in ranges {
                self.w.put(3, r);
            }
        }
    }

    /// Whether a macroblock that may changes the quantiser.
    fn changes(&mut self) -> bool {
        self.tools.packets && self.r.often(4)
    }

    /// Changes the quantiser by 1 or 2.
    fn change(&mut self) {
        let by = self.r.below(4);
        self.w.put(2, by);
        let to = self.quant as i32 + [-1, -2, 1, 2][by as usize];
        self.quant = to.clamp(1, 31) as u32;
    }

    /// How far a point moves.
    fn movement(&mut self, v: i32) {
        let n = size(v);
        let code = ["00", "010", "011", "100", "101", "110"][n as usize];
        self.w.code(code);
        self.w.signed(n, v);
        self.w.flag(true);
    }

    /// An intra macroblock.
    fn intra(&mut self, in_p: bool) {
        let changes = self.changes();
        let kind = (MbType::Intra(changes), 0);
        if in_p {
            self.w.flag(false);
            self.w.code(code_of(&INTER_TYPE, kind));
        } else {
            self.w.code(code_of(&INTRA_TYPE, kind));
        }
        let predicted = self.r.often(5);
        self.w.flag(predicted);
        self.w.code(code_of(&PATTERN, 0));
        let apart = self.quant < [32, 13, 15, 17, 19, 21, 23, 0][self.limit as usize];
        if changes {
            self.change();
        }
        if self.tools.interlaced {
            let by_field = self.r.often(5);
            self.w.flag(by_field);
        }
        for block in 0..if apart { 6 } else { 0 } {
            // Predicted from others with a higher quantiser, a DC term must not fall below 0.
            let v = self.r.within(if self.tools.packets { 3 } else { 12 });
            let table = if block < 4 { &LUMA_SIZE } else { &CHROMA_SIZE };
            self.w.code(code_of(table, size(v) as u8));
            self.w.signed(size(v), v);
        }
    }

    /// A macroblock of a P- or S-picture; gives whether it is skipped.
    fn between(&mut self, kind: u32, range: u32) -> bool {
        if self.r.often(1) {
            self.w.flag(true);
            return true;
        }
        if self.r.often(1) {
            self.intra(true);
            return false;
        }
        let four = self.r.often(3);
        let pattern = self.r.below(64) as u8;
        let changes = !four && self.changes();
        let kind_of = if four {
            MbType::Inter4
        } else {
            MbType::Inter(changes)
        };
        self.w.flag(false);
        self.w.code(code_of(&INTER_TYPE, (kind_of, pattern & 3)));
        let global = kind == S && !four && self.r.often(4);
        if kind == S && !four {
            self.w.flag(global);
        }
        self.w.code(code_of(&PATTERN, 15 - (pattern >> 2)));
        if changes {
            self.change();
        }
        let mut vectors = if four { 4 } else { 1 };
        if self.tools.interlaced {
            self.field_transform(pattern);
            if !four && !global {
                vectors = self.field_vectors(1);
            }
        }
        if !global {
            for _ in 0..vectors {
                self.vector(range);
            }
        }
        self.residual(pattern);
        false
    }

    /// A macroblock of a B-picture.
    fn bidirectional(&mut self, ranges: [u32; 2]) {
        if self.r.often(1) {
            self.w.flag(true);
            return;
        }
        self.w.flag(false);
        let pattern = self.r.below(64) as u8;
        self.w.flag(pattern == 0);
        // Direct, both ways, backward, forward.
        let kind = self.r.below(4);
        self.w.put(kind + 1, 1);
        if pattern != 0 {
            self.w.put(6, pattern.into());
            if kind != 0 {
                let changes = self.changes();
                self.w.flag(changes);
                if changes {
                    let up = self.r.often(5);
                    self.w.flag(up);
                    let to = self.quant as i32 + if up { 2 } else { -2 };
                    self.quant = to.clamp(1, 31) as u32;
                }
            }
        }
        if self.tools.interlaced {
            self.field_transform(pattern);
        }
        if kind == 0 {
            self.vector(1);
        } else {
            let ways = [kind != 2, kind != 3];
            let mut vectors = 1;
            if self.tools.interlaced {
                vectors = self.field_vectors(if kind == 1 { 2 } else { 1 });
            }
            for (range, _) in ranges.into_iter().zip(ways).filter(|(_, used)| *used) {
                for _ in 0..vectors {
                    self.vector(range);
                }
            }
        }
        self.residual(pattern);
    }

    /// Whether the blocks are of one field each, asked where there are any.
    fn field_transform(&mut self, pattern: u8) {
        if pattern != 0 {
            let by_field = self.r.often(5);
            self.w.flag(by_field);
        }
    }

    /// Whether each field has a vector, and then from which fields, `ways` times; gives how many
    /// vectors follow each way.
    fn field_vectors(&mut self, ways: u32) -> u32 {
        let by_field = self.r.often(4);
        self.w.flag(by_field);
        if !by_field {
            return 1;
        }
        let from = self.r.below(1 << (2 * ways));
        self.w.put(2 * ways, from);
        2
    }

    fn vector(&mut self, range: u32) {
        for _ in 0..2 {
            let v = self.r.within(4) as i8;
            self.w.code(code_of(&VECTOR, v));
            if v != 0 {
                let rest = self.r.below(1 << (range - 1));
                self.w.put(range - 1, rest);
            }
        }
    }

    /// The blocks of `pattern`, a DC term each.
    fn residual(&mut self, pattern: u8) {
        for _ in 0..pattern.count_ones() {
            let level = 1 + self.r.below(3) as u8;
            self.w.code(code_of(&coefs::INTER, (1, 0, level)));
            let negative = self.r.often(5);
            self.w.flag(negative);
        }
    }
}
