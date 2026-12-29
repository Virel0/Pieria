// Ported from libmpcdec, Copyright (c) 2005-2009, The Musepack Development Team, under the
// 3-clause BSD licence in this crate's LICENSE-MUSEPACK.
//! Decoding a file's frames in order, on the calling thread: a second of sound takes under a
//! thousandth of one, and each frame's filter bank builds on the frame before.

use std::ops::ControlFlow;

use pieria_core::audio::FloatBlock;
use pieria_core::{Buffered, Error, Limits, Source};

use crate::bits::Bits;
use crate::file::{File, Packet, read_up_to, swap};
use crate::frame::{FRAME, Frame};
use crate::header::{DELAY, HEADER_7, Info};
use crate::sound::Sound;
use crate::{sv7, sv8};

/// Decodes the Musepack file `file`, opened from `source`, from sample `from` of each channel on,
/// calling `each` with its samples in order, up to a frame of them at a time, until the file ends
/// or `each` says to stop, within `limits`. A frame whose bits don't add up is left out, with the
/// rest of its packet in stream version 8, and a file in which every one is gives the first one's
/// error. Gives the frames decoded.
///
/// From any sample on the samples are the ones a decode from the start gives, but for the noise
/// that stands in for bands left out by an encoder told to, which in version 8 comes out
/// different.
pub fn each_block<S: Source + ?Sized>(
    source: &S,
    file: &File,
    limits: &Limits,
    from: u64,
    mut each: impl FnMut(&FloatBlock<'_>) -> Result<ControlFlow<()>, Error>,
) -> Result<u64, Error> {
    let info = &file.info;
    let mut out = Output::new(info, from, &mut each);
    if out.left > 0 {
        let source = &Buffered::new(source);
        let ended = if info.version == 7 {
            words(source, file, from, &mut out)?
        } else {
            packets(source, file, limits, from, &mut out)?
        };
        if ended.is_continue() {
            out.flush()?;
        }
    }
    match out.first_error {
        Some(e) if out.decoded == 0 => Err(e),
        _ => Ok(out.decoded),
    }
}

/// Where the sound of `file`, opened from `source`, ends, by the lengths of its packets or, in
/// stream version 7, of its frames, every one of which is stepped through; `None` where the file
/// ends first.
pub fn end<S: Source + ?Sized>(source: &S, file: &File) -> Result<Option<u64>, Error> {
    let size = source.size().unwrap_or(u64::MAX);
    let mut at = file.start;
    if file.info.version == 7 {
        let source = &Buffered::new(source);
        let mut data = Vec::new();
        let mut bit = HEADER_7;
        for _ in 0..file.info.frames {
            match read_bits(source, file.start, bit, 20, &mut data)? {
                Some(mut bits) => bit += 20 + u64::from(bits.read(20)),
                None => return Ok(None),
            }
        }
        // The last frame's count of samples, and the rest of its word.
        at += (bit + 11).div_ceil(32) * 4;
    } else {
        while let Some(packet) = Packet::at(source, at)? {
            at = packet.end();
            if &packet.key == b"SE" || at > size {
                return Ok((at <= size).then_some(at));
            }
        }
        return Ok(None);
    }
    Ok((at <= size).then_some(at))
}

/// Decodes version 7's frames, each a length of 20 bits and as many bits. A frame's scale factors
/// build on those before, so those of every frame before `from` are read.
fn words<S: Source + ?Sized>(
    source: &S,
    file: &File,
    from: u64,
    out: &mut Output<'_>,
) -> Result<ControlFlow<()>, Error> {
    let info = &file.info;
    let first = from / FRAME as u64;
    out.skip = DELAY + from % FRAME as u64;
    let mut frame = Frame::default();
    let mut data = Vec::new();
    let mut at = HEADER_7;
    // One frame past those counted may hold the end of the filter bank's delay.
    for index in 0..=info.frames {
        let len = match read_bits(source, file.start, at, 20, &mut data)? {
            Some(mut bits) => u64::from(bits.read(20)),
            None => break,
        };
        at += 20;
        let last = index + 1 == info.frames;
        let Some(mut bits) = read_bits(source, file.start, at, len + 11, &mut data)? else {
            break;
        };
        let start = bits.position() as u64;
        let read = sv7::read(&mut frame, &mut bits, info, index < first);
        let whole = read.is_ok() && bits.position() as u64 - start == len;
        at += len;
        if last {
            at += 11;
            if whole && info.gapless {
                out.end_in(bits.read(11));
            }
        }
        if !whole {
            out.damaged(file.start + at / 8);
        } else if index >= first && out.frame(&frame)?.is_break() {
            return Ok(ControlFlow::Break(()));
        }
    }
    Ok(ControlFlow::Continue(()))
}

/// A reader at bit `at` of the words at `start`, with at least `len` bits after it read into
/// `data`, zeros where the file ends first; `None` where it ends before `at`.
fn read_bits<'a, S: Source + ?Sized>(
    source: &S,
    start: u64,
    at: u64,
    len: u64,
    data: &'a mut Vec<u8>,
) -> Result<Option<Bits<'a>>, Error> {
    let word = at / 32 * 4;
    let skip = at % 32;
    // At most 2^20 bits and a word more.
    data.clear();
    data.resize((skip + len).div_ceil(32) as usize * 4, 0);
    let got = read_up_to(source, start.saturating_add(word), data)?;
    if got as u64 * 8 <= skip {
        return Ok(None);
    }
    swap(data);
    let mut bits = Bits::new(data);
    bits.read(skip as u32);
    Ok(Some(bits))
}

/// Decodes version 8's packets from the one `from` is in on.
fn packets<S: Source + ?Sized>(
    source: &S,
    file: &File,
    limits: &Limits,
    from: u64,
    out: &mut Output<'_>,
) -> Result<ControlFlow<()>, Error> {
    let info = &file.info;
    let length = info.packet_frames * FRAME as u64;
    let from = from.saturating_add(info.silence);
    let mut before = from / length;
    out.skip = DELAY + from % length;
    let mut frame = Frame::default();
    let mut data = Vec::new();
    let mut at = file.start;
    while let Some(packet) = Packet::at(source, at)? {
        at = packet.end();
        match &packet.key {
            b"SE" => break,
            b"AP" if before > 0 => before -= 1,
            b"AP" => {
                let len = source.size().map_or(packet.len, |size| {
                    packet.len.min(size.saturating_sub(packet.from))
                });
                data.resize(limits.allocation(len, packet.from)?, 0);
                let got = read_up_to(source, packet.from, &mut data)?;
                data.truncate(got);
                let mut bits = Bits::new(&data);
                for index in 0..info.packet_frames {
                    sv8::read(&mut frame, &mut bits, info, index == 0);
                    if bits.overrun() {
                        out.damaged(packet.from);
                        break;
                    }
                    if out.frame(&frame)?.is_break() {
                        return Ok(ControlFlow::Break(()));
                    }
                }
            }
            _ => {}
        }
    }
    Ok(ControlFlow::Continue(()))
}

/// Hands decoded frames on, cut to the samples asked for, and counts them.
struct Output<'a> {
    info: &'a Info,
    each: &'a mut dyn FnMut(&FloatBlock<'_>) -> Result<ControlFlow<()>, Error>,
    sound: Sound,
    /// The frame's samples, and those of them handed on where that isn't all.
    samples: Vec<f32>,
    part: Vec<f32>,
    /// Samples still to leave out, and to hand on after them.
    skip: u64,
    left: u64,
    decoded: u64,
    first_error: Option<Error>,
}

impl<'a> Output<'a> {
    fn new(
        info: &'a Info,
        from: u64,
        each: &'a mut dyn FnMut(&FloatBlock<'_>) -> Result<ControlFlow<()>, Error>,
    ) -> Self {
        Self {
            info,
            each,
            sound: Sound::default(),
            samples: vec![0.0; FRAME * usize::from(info.channels)],
            part: Vec::new(),
            skip: 0,
            left: info
                .samples
                .map_or(u64::MAX, |all| all.saturating_sub(from)),
            decoded: 0,
            first_error: None,
        }
    }

    /// Hands on what of `frame` was asked for, and says to stop after the last sample.
    fn frame(&mut self, frame: &Frame) -> Result<ControlFlow<()>, Error> {
        self.decoded += 1;
        self.sound
            .frame(frame, self.info.max_band, &mut self.samples);
        let skip = self.skip.min(FRAME as u64) as usize;
        self.skip -= skip as u64;
        let len = ((FRAME - skip) as u64).min(self.left) as usize;
        self.left -= len as u64;
        let samples = if len == FRAME {
            &self.samples
        } else {
            self.part.clear();
            for channel in self.samples.as_chunks::<FRAME>().0 {
                let part = channel.get(skip..skip + len).unwrap_or_default();
                self.part.extend_from_slice(part);
            }
            &self.part
        };
        let block = FloatBlock {
            sample_rate: self.info.sample_rate,
            channels: self.info.channels,
            len,
            samples,
        };
        if len > 0 && (self.each)(&block)?.is_break() || self.left == 0 {
            return Ok(ControlFlow::Break(()));
        }
        Ok(ControlFlow::Continue(()))
    }

    /// Takes the last frame's own word for how many of its samples count, 0 being all, where it
    /// isn't the header's.
    fn end_in(&mut self, last: u32) {
        let last = if last == 0 {
            FRAME as u64
        } else {
            u64::from(last).min(FRAME as u64)
        };
        let end = (self.info.frames - 1) * FRAME as u64 + last;
        let said = self.info.samples.unwrap_or(end);
        self.left = (self.left + end).saturating_sub(said);
    }

    fn damaged(&mut self, at: u64) {
        self.first_error.get_or_insert(Error::Invalid {
            at,
            what: "a Musepack frame that doesn't end where it should",
        });
    }

    /// Hands on what the filter bank still holds, where the file has no frame to push it out.
    fn flush(&mut self) -> Result<(), Error> {
        if self.decoded > 0 && self.left <= DELAY {
            let mut silence = Frame::default();
            silence.silence();
            self.decoded -= 1;
            self.frame(&silence).map(|_| ())?;
        }
        Ok(())
    }
}
