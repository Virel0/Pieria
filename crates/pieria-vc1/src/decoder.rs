//! The decoder's front: the stream taken a unit at a time, its headers read, each picture
//! decoded into a frame, and the frames given out in display order (clause 5.4).

use pieria_core::{Error, Limits};
use pieria_headers::nal;
use pieria_headers::vc1::{self, Coding, EntryPoint, FrameCoding, PictureType, Sequence};

use crate::order::{Order, Part};
use crate::output::{Meta, Picture, Stats};

/// Which profile the stream is in, once its first unit says, and its headers so far.
#[derive(Debug, Default)]
enum Mode {
    #[default]
    Unknown,
    Advanced {
        sequence: Option<Sequence>,
        entry: Option<EntryPoint>,
    },
    SimpleMain {
        coding: Coding,
        level: u8,
    },
}

/// An Advanced profile frame being gathered: its BDUs' payloads, emulation prevention taken
/// out, each with its start code suffix.
#[derive(Debug, Default)]
struct Gathered {
    units: Vec<(u8, Vec<u8>)>,
    bytes: usize,
    tag: Option<u64>,
}

/// Decodes a VC-1 stream to pictures in display order.
///
/// Give it, with [`Decoder::push`], an Advanced profile stream's units, each the bytes after
/// a start code (its suffix first), or a Simple or Main profile stream's annex L sequence
/// layer and then each frame as stored; then call [`Decoder::finish`]. Each picture comes out
/// through the callback as soon as it can: a B picture once decoded, an anchor when the next
/// anchor comes.
#[derive(Debug, Default)]
pub struct Decoder {
    pub(crate) limits: Limits,
    mode: Mode,
    gathered: Option<Gathered>,
    /// The pictures' order, the frames they are decoded into and predict from.
    pub(crate) order: Order,
    /// The rounding control value of the Simple and Main profiles (clause 8.3.7).
    rounding: bool,
    tag: Option<u64>,
    /// Whether the entry point's range mapping is left to the caller.
    pub(crate) unmapped: bool,
    /// Whether only luma is decoded.
    pub(crate) luma_only: bool,
    pub(crate) stats: Stats,
}

/// What a callback is given each picture through.
pub type Sink<'s> = dyn FnMut(&Picture<'_>) + 's;

impl Decoder {
    /// A decoder at a stream's start, within `limits`.
    pub fn new(limits: Limits) -> Self {
        Self {
            limits,
            ..Self::default()
        }
    }

    /// Tags the units pushed from now on with `tag`, such as the place of the frame of a file
    /// they came from: the pictures they start carry it when given out.
    pub fn set_tag(&mut self, tag: Option<u64>) {
        self.tag = tag;
    }

    /// Leaves the entry point's range mapping (clauses 6.2.15 and 6.2.16) to the caller:
    /// pictures then come out as decoded, each naming the mapping in
    /// [`Picture::range_map`]. Otherwise the decoder scales each picture as it goes out.
    pub fn leave_range_mapping(&mut self) {
        self.unmapped = true;
    }

    /// Decodes the luma plane alone, whose samples depend on no colour difference: that of the
    /// pictures given out is all mid-grey. To be asked for before the first unit.
    pub fn set_luma_only(&mut self, luma_only: bool) {
        self.luma_only = luma_only;
    }

    /// What the decoder has done so far.
    pub fn stats(&self) -> Stats {
        self.stats
    }

    /// Takes the stream's next unit, giving `out` each picture that is ready. Fails on a
    /// stream past the limits, and as unsupported on a picture coded at a smaller size
    /// (`RESPIC`), once `out` has the pictures before it; damage within a picture isn't an error:
    /// what it hides is concealed and counted.
    pub fn push(&mut self, unit: &[u8], out: &mut Sink<'_>) -> Result<(), Error> {
        let taken = self.take(unit, out);
        self.or_drain(taken, out)
    }

    /// Ends the stream: decodes the frame being gathered and gives out the last anchor.
    pub fn finish(&mut self, out: &mut Sink<'_>) -> Result<(), Error> {
        let ended = self.end_frame(out);
        self.or_drain(ended, out)?;
        self.end(out)
    }

    /// `result`, with the pictures worker threads still decode given out first if it is an error, as
    /// one thread has given them out by then.
    fn or_drain(&mut self, result: Result<(), Error>, out: &mut Sink<'_>) -> Result<(), Error> {
        if result.is_err() {
            // Of two errors the first is the one to tell.
            let _ = self.drain(out, true);
        }
        result
    }

    /// Takes the stream's next unit.
    fn take(&mut self, unit: &[u8], out: &mut Sink<'_>) -> Result<(), Error> {
        if matches!(self.mode, Mode::Unknown)
            && let Ok(layer) = vc1::parse_sequence_layer(unit)
            && let vc1::StructC::SimpleMain(m) = layer.struct_c
        {
            let coding = Coding::simple_main(&m, layer.width, layer.height);
            self.mode = Mode::SimpleMain {
                coding,
                level: layer.level,
            };
            return Ok(());
        }
        if let Mode::SimpleMain { coding, level } = &self.mode {
            let (coding, level) = (*coding, *level);
            return self.simple_main_frame(unit, &coding, level, out);
        }
        self.advanced_unit(unit, out)
    }

    /// An Advanced profile unit, by its start code suffix (annex E, table 256).
    fn advanced_unit(&mut self, unit: &[u8], out: &mut Sink<'_>) -> Result<(), Error> {
        let Some((&suffix, body)) = unit.split_first() else {
            return Ok(());
        };
        if matches!(self.mode, Mode::Unknown) {
            self.mode = Mode::Advanced {
                sequence: None,
                entry: None,
            };
        }
        match suffix {
            vc1::SEQUENCE_HEADER => {
                self.end_frame(out)?;
                if let Mode::Advanced { sequence, entry } = &mut self.mode {
                    *sequence = vc1::parse_sequence_header(&nal::rbsp(body)).ok();
                    *entry = None;
                }
            }
            vc1::ENTRY_POINT => {
                self.end_frame(out)?;
                if let Mode::Advanced { sequence, entry } = &mut self.mode {
                    *entry = sequence
                        .as_ref()
                        .and_then(|s| vc1::parse_entry_point(&nal::rbsp(body), s).ok());
                    if entry.is_some_and(|e| e.broken_link) {
                        self.order.break_link();
                    }
                }
            }
            vc1::FRAME => {
                self.end_frame(out)?;
                self.gathered = Some(Gathered {
                    tag: self.tag,
                    ..Gathered::default()
                });
                self.append(suffix, body, true)?;
            }
            vc1::SLICE | vc1::FIELD => self.append(suffix, body, true)?,
            vc1::END_OF_SEQUENCE => self.end_frame(out)?,
            // User data, and the suffixes annex E.5 has decoders discard with their data.
            0x1B..=0x40 => {}
            // A suffix no BDU has: start code emulation inside the BDU before, kept in it.
            _ => self.append(suffix, body, false)?,
        }
        Ok(())
    }

    /// Adds a BDU to the frame being gathered: as a unit of its own, or (start code
    /// emulation) as more of the last, its start code with it.
    fn append(&mut self, suffix: u8, body: &[u8], own: bool) -> Result<(), Error> {
        let Some(frame) = self.gathered.as_mut() else {
            return Ok(());
        };
        frame.bytes = frame.bytes.saturating_add(body.len() + 4);
        self.limits.allocation(frame.bytes as u64, 0)?;
        match frame.units.last_mut() {
            Some((_, data)) if !own => {
                data.extend_from_slice(&[0, 0, 1, suffix]);
                data.extend_from_slice(body);
            }
            _ => frame.units.push((suffix, nal::rbsp(body))),
        }
        Ok(())
    }

    /// Decodes the Advanced profile frame being gathered, if any.
    fn end_frame(&mut self, out: &mut Sink<'_>) -> Result<(), Error> {
        let Some(frame) = self.gathered.take() else {
            return Ok(());
        };
        let Mode::Advanced {
            sequence: Some(sequence),
            entry,
        } = &self.mode
        else {
            self.stats.skipped += 1;
            return Ok(());
        };
        let Some(entry) = entry else {
            self.stats.skipped += 1;
            return Ok(());
        };
        let coding = Coding::advanced(sequence, entry);
        let meta = Meta {
            size: coding.size,
            stream: crate::output::Stream {
                profile: coding.profile,
                level: sequence.level,
                max_size: (sequence.max_coded_width, sequence.max_coded_height),
                interlaced: sequence.interlace && !sequence.psf,
            },
            tag: frame.tag,
            range_map: [entry.range_map_y, entry.range_map_uv],
            ..Meta::default()
        };
        crate::advanced::frame(self, frame.units, &coding, meta, out)
    }

    /// A Simple or Main profile frame, as stored.
    fn simple_main_frame(
        &mut self,
        data: &[u8],
        coding: &Coding,
        level: u8,
        out: &mut Sink<'_>,
    ) -> Result<(), Error> {
        let header = match vc1::parse_picture(data, coding, &self.limits) {
            Ok(h) => h,
            Err(e @ Error::TooLarge { .. }) => return Err(e),
            Err(_) => {
                self.stats.dropped += 1;
                return Ok(());
            }
        };
        let mut header = header;
        if header.respic != 0 {
            return Err(Error::Unsupported {
                at: 0,
                what: "VC-1 pictures coded at a smaller size",
            });
        }
        // RND is 1 for each I and BI picture and toggles at each P picture; B and skipped
        // pictures keep the last (clause 8.3.7).
        match header.kind {
            PictureType::I | PictureType::Bi => self.rounding = true,
            PictureType::P => self.rounding = !self.rounding,
            PictureType::B | PictureType::Skipped => {}
        }
        header.rounding = self.rounding;
        let rows = coding.macroblocks().1 as usize;
        let parts = vec![Part {
            unit: 0,
            bit: header.header_bits as usize,
            rows: (0, rows),
        }];
        let meta = Meta {
            kind: header.kind,
            coding: FrameCoding::Progressive,
            size: coding.size,
            stream: crate::output::Stream {
                profile: coding.profile,
                level,
                max_size: coding.size,
                interlaced: false,
            },
            top_field_first: true,
            tag: self.tag,
            range_reduced: header.range_reduced,
            ..Meta::default()
        };
        self.picture(coding, header, (vec![data.to_vec()], parts), meta, out)
    }

    /// The limits the decoder works within.
    pub(crate) fn limits(&self) -> &Limits {
        &self.limits
    }

    /// Counts a picture whose header didn't read.
    pub(crate) fn count_dropped(&mut self) {
        self.stats.dropped += 1;
    }
}
