//! A picture's packets, each of which can be read without those before it, and the blocks of a
//! macroblock.

use pieria_mpeg2::parts::Bits;

use super::{Corrupt, Mb, Reader};
use crate::block::{self, Intra};
use crate::headers::{DC_LIMITS, PictureType};
use crate::tables::{SCAN, TABLES};

impl Reader<'_> {
    /// Reads every packet of the picture, concealing the macroblocks none holds.
    pub(super) fn packets<'d>(&mut self, bits: &mut Bits<'d>, data: &'d [u8]) {
        let count = self.out.mbs.len();
        let mut at = 0;
        loop {
            let read = self.packet(bits, &mut at);
            if read.is_err() {
                self.out.lost.damaged += 1;
            }
            if at >= count {
                return;
            }
            let next = self.next_packet(bits, data, at);
            self.conceal(at, next.unwrap_or(count));
            let Some(next) = next else {
                return;
            };
            // The bottom field's vectors go on in the same row, as ffmpeg's decoder and encoder have it.
            let new_row = next.div_ceil(self.width) > at.div_ceil(self.width);
            for [top, bottom] in &mut self.last {
                *top = [0; 2];
                if new_row {
                    *bottom = [0; 2];
                }
            }
            at = next;
            self.packet += 1;
        }
    }

    /// Reads macroblocks from `at` on, up to a packet's marker or the picture's end.
    fn packet(&mut self, bits: &mut Bits<'_>, at: &mut usize) -> Result<(), Corrupt> {
        if self.job.layer.partitioned && self.job.header.kind != PictureType::B {
            return self.partitions(bits, at);
        }
        let resync = self.job.layer.resync;
        while *at < self.out.mbs.len() {
            if resync && self.marker(bits).is_some() {
                return Ok(());
            }
            self.macroblock(bits, *at)?;
            *at += 1;
        }
        Ok(())
    }

    /// How many zeros a packet's marker starts with, before a one.
    fn marker_zeros(&self) -> u32 {
        let [forward, backward] = self.range.map(u32::from);
        match self.job.header.kind {
            PictureType::I => 16,
            PictureType::B => 15 + forward.max(backward).max(2),
            _ => 15 + forward,
        }
    }

    /// How many bits of stuffing and marker come next, if they do: a zero, ones up to a whole byte,
    /// and the marker.
    #[inline]
    fn marker(&self, bits: &Bits<'_>) -> Option<u32> {
        let stuffing = 8 - (bits.position() % 8) as u32;
        let next = bits.peek(32);
        if next >> (32 - stuffing) != (1 << (stuffing - 1)) - 1 {
            return None;
        }
        let zeros = self.marker_zeros();
        let rest = next << stuffing;
        (rest >> (31 - zeros) == 1).then_some(stuffing + zeros + 1)
    }

    /// Goes to the first packet from here on that starts at macroblock `at` or later, reads its
    /// header, and gives its first macroblock.
    fn next_packet<'d>(&mut self, bits: &mut Bits<'d>, data: &'d [u8], at: usize) -> Option<usize> {
        if !self.job.layer.resync {
            return None;
        }
        if let Some(n) = self.marker(bits) {
            bits.skip(n);
            if let Some(next) = self.packet_header(bits, at) {
                return Some(next);
            }
        }
        let zeros = self.marker_zeros();
        let mut byte = bits.position().div_ceil(8);
        while byte + 3 < data.len() {
            let mut b = Bits::new(data);
            b.skip(byte as u32 * 8);
            byte += 1;
            if b.read(zeros + 1) != 1 {
                continue;
            }
            if let Some(next) = self.packet_header(&mut b, at) {
                *bits = b;
                return Some(next);
            }
        }
        None
    }

    /// Reads a packet's header after its marker: its first macroblock, its quantiser and, where they
    /// are sent again, the picture's times, type and ranges. A header before `at`, or one that can't
    /// be right, changes nothing.
    fn packet_header(&mut self, bits: &mut Bits<'_>, at: usize) -> Option<usize> {
        let count = self.out.mbs.len();
        let first = bits.read(usize::BITS - count.saturating_sub(1).leading_zeros()) as usize;
        let quant = bits.read(5) as u8;
        if first >= count || first < at || quant == 0 {
            return None;
        }
        let (mut range, mut dc_limit) = (self.range, self.dc_limit);
        if bits.bit() {
            while bits.bit() {}
            bits.skip(1);
            bits.skip(self.job.layer.time_bits);
            bits.skip(1);
            // The picture's type again.
            bits.skip(2);
            let limit = bits.read(3) as usize;
            if self.job.header.kind == PictureType::S {
                return None;
            }
            let [forward, backward] = &mut range;
            if self.job.header.kind != PictureType::I {
                *forward = bits.read(3) as u8;
            }
            if self.job.header.kind == PictureType::B {
                *backward = bits.read(3) as u8;
            }
            if range.contains(&0) {
                return None;
            }
            dc_limit = DC_LIMITS.get(limit).copied().unwrap_or(0);
        }
        if bits.overrun() {
            return None;
        }
        (self.range, self.dc_limit, self.quant) = (range, dc_limit, quant);
        Some(first)
    }

    /// Makes the macroblocks from `from` to `to` the reference frame's at their place.
    fn conceal(&mut self, from: usize, to: usize) {
        // Those the frame after a B-picture skips have no bits here either: the packet that ended
        // before them may well have said all there was to say.
        let between = self.job.between.as_ref();
        let skips = between.is_some_and(|b| b.next_is_p);
        let next = self.next.get(from..to).unwrap_or_default().iter();
        let unsaid = next
            .map(|n| skips && n.skipped)
            .chain(std::iter::repeat(false));
        let mbs = self.out.mbs.get_mut(from..to).unwrap_or_default();
        for (mb, skipped) in mbs.iter_mut().zip(unsaid) {
            *mb = Mb {
                from: [true, false],
                skipped,
                ..Mb::default()
            };
            self.out.lost.concealed += u32::from(!skipped);
        }
    }

    /// Reads the blocks of an intra macroblock: whether its levels are predicted, which blocks have
    /// more than a DC term, and the DC differences where they were read before.
    pub(super) fn intra_blocks(
        &mut self,
        bits: &mut Bits<'_>,
        col: usize,
        (predict, pattern): (bool, u8),
        differences: Option<[i32; 6]>,
        mb: &mut Mb,
    ) -> Result<(), Corrupt> {
        self.neighbours.start(col, self.packet, mb.quant);
        let own_dc = mb.dc_quant < self.dc_limit;
        for n in 0..6 {
            let how = Intra {
                col,
                packet: self.packet,
                quant: mb.quant,
                own_dc,
                predict,
                vertical: self.job.header.vertical_scan,
                coded: pattern & (32 >> n) != 0,
            };
            let difference = match differences {
                Some(d) => d.get(n).copied().unwrap_or(0),
                None if own_dc => block::dc_difference(bits, n < 4)?,
                None => 0,
            };
            let before = self.out.levels.len();
            let dc = block::intra(
                bits,
                n,
                &how,
                difference,
                &mut self.neighbours,
                &mut self.out.levels,
            )?;
            let count = self.out.levels.len() - before;
            if let (Some(d), Some(c)) = (mb.dc.get_mut(n), mb.counts.get_mut(n)) {
                (*d, *c) = (dc, count as u8);
            }
        }
        Ok(())
    }

    /// Reads the blocks of an inter macroblock that `pattern` names.
    pub(super) fn inter_blocks(
        &mut self,
        bits: &mut Bits<'_>,
        pattern: u8,
        mb: &mut Mb,
    ) -> Result<(), Corrupt> {
        let [zigzag, _, vertical] = &SCAN;
        let scan = if self.job.header.vertical_scan {
            vertical
        } else {
            zigzag
        };
        let [_, table] = &TABLES.coefs;
        for (n, count) in mb.counts.iter_mut().enumerate() {
            if pattern & (32 >> n) == 0 {
                continue;
            }
            let before = self.out.levels.len();
            block::levels(bits, table, scan, 0, &mut self.out.levels)?;
            *count = (self.out.levels.len() - before) as u8;
        }
        Ok(())
    }
}
