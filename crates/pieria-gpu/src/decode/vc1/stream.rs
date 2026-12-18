//! [`Stream`]: a VC-1 stream taken a unit at a time, turned into the steps a GPU decoder takes.

use pieria_core::{Error, Limits};
use pieria_headers::nal;
use pieria_headers::vc1::{self, Coding, EntryPoint, PictureHeader, PictureType, Sequence};

use super::{Entry, Slice, Vc1Step};
use crate::decode::error::unsupported;
use crate::decode::{Codec, DecodeError, Format, Stats};

/// A start code's prefix, which every Advanced profile BDU is stored after.
const PREFIX: [u8; 3] = [0, 0, 1];

/// A VC-1 stream being decoded. Give it, with [`Stream::push`], an Advanced profile stream's
/// units, each the bytes after a start code (its suffix first), or a Simple or Main profile
/// stream's annex L sequence layer and then each frame as stored; each call adds the steps a
/// GPU decoder must take, in order.
///
/// Pictures before the first I picture are skipped, as are B pictures whose earlier anchor
/// isn't there (at the start, or after an entry point with `BROKEN_LINK`). A picture whose
/// header doesn't read is dropped. What the GPU path doesn't decode is refused as the first
/// picture needing it comes: interlaced field pictures, pictures coded at a smaller size
/// (`RESPIC`) and range reduced pictures (`RANGEREDFRM`).
#[derive(Default)]
pub struct Stream {
    limits: Limits,
    profile: Profile,
    /// The Advanced profile frame being gathered: its BDUs, each after its start code, where
    /// each starts, and the tag of the unit it started in.
    frame: Option<Gathered>,
    /// The anchor before the last, and the last.
    previous: Option<Anchor>,
    last: Option<Anchor>,
    /// Whether the last anchor waits to be put out.
    waiting: bool,
    /// The pictures put out so far, numbering the next.
    shown: i32,
    /// The tag given for the unit pushed now ([`Stream::set_tag`]).
    tag: Option<u64>,
    /// Whether pictures report the tag of the frame at their place ([`Stream::tag_by_place`]).
    by_place: bool,
    /// The tags of the frame before the last one begun, and of the last one begun, whether or
    /// not a picture came of them.
    before: Option<u64>,
    latest: Option<u64>,
    /// The rounding control value of the Simple and Main profiles, which their headers don't
    /// code (clause 8.3.7).
    rounding: bool,
    stats: Stats,
}

/// Which profile the stream is in, once its first unit says, and its headers so far.
#[derive(Default)]
enum Profile {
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

/// An Advanced profile frame being gathered.
struct Gathered {
    data: Vec<u8>,
    starts: Vec<usize>,
    tag: Option<u64>,
}

/// An anchor (I or P picture, or a skipped one) in its slot.
#[derive(Debug, Clone, Copy)]
struct Anchor {
    slot: u8,
    tag: Option<u64>,
    /// Whether a B picture may refer to it as its earlier anchor: not across a broken link.
    linked: bool,
}

impl Stream {
    /// A stream at its start; `limits` bound each picture's data and bitplanes.
    pub fn new(limits: &Limits) -> Self {
        Self {
            limits: *limits,
            ..Self::default()
        }
    }

    /// Tags the units pushed from now on with `tag`, such as the place of the frame of a file
    /// they came from: the pictures they start report it when put out.
    pub fn set_tag(&mut self, tag: Option<u64>) {
        self.tag = tag;
    }

    /// Has each picture put out report, instead of the tag of the frame it came from, the tag
    /// of the frame that stands in decoding order where the picture stands in output order.
    /// Pictures are decoded anchors first and put out with each anchor after the B pictures
    /// that follow it (clause 5.4), so the n-th frame's place in output order is taken by: for
    /// a B picture, the frame before it; for an anchor, the frame before the next anchor, or
    /// the last frame at the stream's end. Frames no picture comes of keep their places. A
    /// caller that holds the frames' times, sorted, thus finds each picture's time whether its
    /// container stores decoding times or presentation times.
    pub fn tag_by_place(&mut self) {
        self.by_place = true;
    }

    /// Notes that a frame tagged as the units pushed now begins.
    fn begin_frame(&mut self) {
        self.before = self.latest;
        self.latest = self.tag;
    }

    /// The tag a picture put out reports: `own`, its frame's, or by its place the tag of the
    /// frame before the one being decoded, or at the stream's end (`ending`) of the last.
    fn reported(&self, own: Option<u64>, ending: bool) -> Option<u64> {
        if !self.by_place {
            return own;
        }
        if ending { self.latest } else { self.before }.or(own)
    }

    /// What the stream held besides its pictures, so far.
    pub fn stats(&self) -> Stats {
        self.stats
    }

    /// Takes the next unit, adding to `steps` what it lets a decoder do. Refuses a stream the
    /// GPU path doesn't decode, and one going past the limits.
    pub fn push(&mut self, unit: &[u8], steps: &mut Vec<Vc1Step>) -> Result<(), DecodeError> {
        if matches!(self.profile, Profile::Unknown)
            && let Ok(layer) = vc1::parse_sequence_layer(unit)
            && let vc1::StructC::SimpleMain(m) = layer.struct_c
        {
            let coding = Coding::simple_main(&m, layer.width, layer.height);
            self.profile = Profile::SimpleMain {
                coding,
                level: layer.level,
            };
            return Ok(());
        }
        if let Profile::SimpleMain { coding, level } = self.profile {
            return self.simple_main_frame(unit, &coding, level, steps);
        }
        self.advanced_unit(unit, steps)
    }

    /// Ends the stream: decodes the frame being gathered and puts out the last anchor.
    pub fn finish(&mut self, steps: &mut Vec<Vc1Step>) -> Result<(), DecodeError> {
        self.end_frame(steps)?;
        self.put_out_anchor(steps, true);
        Ok(())
    }

    /// An Advanced profile unit, by its start code suffix (annex E, table 256).
    fn advanced_unit(&mut self, unit: &[u8], steps: &mut Vec<Vc1Step>) -> Result<(), DecodeError> {
        let Some((&suffix, body)) = unit.split_first() else {
            return Ok(());
        };
        if matches!(self.profile, Profile::Unknown) {
            self.profile = Profile::Advanced {
                sequence: None,
                entry: None,
            };
        }
        match suffix {
            vc1::SEQUENCE_HEADER => {
                self.end_frame(steps)?;
                if let Profile::Advanced { sequence, entry } = &mut self.profile {
                    *sequence = vc1::parse_sequence_header(&nal::rbsp(body)).ok();
                    *entry = None;
                }
            }
            vc1::ENTRY_POINT => {
                self.end_frame(steps)?;
                self.entry_point(body);
            }
            vc1::FRAME => {
                self.end_frame(steps)?;
                self.begin_frame();
                self.frame = Some(Gathered {
                    data: Vec::new(),
                    starts: Vec::new(),
                    tag: self.tag,
                });
                self.append(unit, true)?;
            }
            vc1::SLICE | vc1::FIELD => self.append(unit, true)?,
            vc1::END_OF_SEQUENCE => self.end_frame(steps)?,
            // User data, and the suffixes annex E.5 has decoders discard with their data.
            0x1B..=0x40 => {}
            // A suffix no BDU has: start code emulation inside the BDU before, kept in it.
            _ => self.append(unit, false)?,
        }
        Ok(())
    }

    /// Reads an entry point after the sequence header; one that doesn't read leaves none, so
    /// pictures are dropped until the next.
    fn entry_point(&mut self, body: &[u8]) {
        let Profile::Advanced { sequence, entry } = &mut self.profile else {
            return;
        };
        *entry = sequence
            .as_ref()
            .and_then(|s| vc1::parse_entry_point(&nal::rbsp(body), s).ok());
        if entry.is_some_and(|e| e.broken_link)
            && let Some(last) = self.last.as_mut()
        {
            last.linked = false;
        }
    }

    /// Adds `unit` to the frame being gathered, after a start code: as a BDU of its own, or
    /// as part of the last.
    fn append(&mut self, unit: &[u8], own: bool) -> Result<(), DecodeError> {
        let Some(frame) = self.frame.as_mut() else {
            return Ok(());
        };
        let bytes = frame.data.len() + PREFIX.len() + unit.len();
        self.limits
            .allocation(bytes as u64, 0)
            .map_err(DecodeError::Limit)?;
        if own {
            frame.starts.push(frame.data.len());
        }
        frame.data.extend_from_slice(&PREFIX);
        frame.data.extend_from_slice(unit);
        Ok(())
    }

    /// Decodes the frame being gathered, if any.
    fn end_frame(&mut self, steps: &mut Vec<Vc1Step>) -> Result<(), DecodeError> {
        let Some(frame) = self.frame.take() else {
            return Ok(());
        };
        let Profile::Advanced {
            sequence: Some(sequence),
            entry,
        } = self.profile
        else {
            self.stats.skipped_pictures += 1;
            return Ok(());
        };
        let Some(entry) = entry else {
            self.stats.dropped_pictures += 1;
            return Ok(());
        };
        let coding = Coding::advanced(&sequence, &entry);
        let Some((header, slices)) = self.read_frame(&frame, &coding)? else {
            self.stats.dropped_pictures += 1;
            return Ok(());
        };
        let format = format(
            &coding,
            (sequence.max_coded_width, sequence.max_coded_height),
            sequence.level,
            sequence.interlace && !sequence.psf,
        );
        let picture = Picture {
            format,
            coding,
            entry: Entry {
                broken_link: entry.broken_link,
                closed_entry: entry.closed_entry,
                range_map_y: entry.range_map_y,
                range_map_uv: entry.range_map_uv,
            },
            header,
            bitstream: frame.data,
            slices,
            tag: frame.tag,
        };
        self.picture(picture, steps)
    }

    /// Reads a gathered frame's picture header and slice headers, or None where one doesn't
    /// read.
    fn read_frame(
        &self,
        frame: &Gathered,
        coding: &Coding,
    ) -> Result<Option<(PictureHeader, Vec<Slice>)>, DecodeError> {
        let mut header = None;
        let mut slices: Vec<Slice> = Vec::with_capacity(frame.starts.len());
        let ends = frame
            .starts
            .iter()
            .skip(1)
            .copied()
            .chain([frame.data.len()]);
        for (&start, end) in frame.starts.iter().zip(ends) {
            let bdu = frame.data.get(start..end).unwrap_or_default();
            let (suffix, payload) = match bdu.get(PREFIX.len()..).and_then(<[u8]>::split_first) {
                Some((&s, p)) => (s, p),
                None => return Ok(None),
            };
            let rbdu = nal::rbsp(payload);
            let read_slice = |after| read(vc1::parse_slice(&rbdu, coding, after, &self.limits));
            let (bits, row) = match (suffix, slices.last_mut()) {
                (vc1::FRAME, None) => {
                    match read(vc1::parse_picture(&rbdu, coding, &self.limits))? {
                        Some(h) => {
                            let bits = h.header_bits;
                            header = Some(h);
                            (bits, 0)
                        }
                        None => return Ok(None),
                    }
                }
                (vc1::SLICE, Some(last)) => match read_slice(last.row)? {
                    Some(s) => (s.header_bits, s.address),
                    None => {
                        extend(last, end)?;
                        continue;
                    }
                },
                // A field start code after a frame that isn't two fields (field pictures are
                // refused as the frame header is read) can't be one: it is start code
                // emulation in the data before, as in a stream stored unescaped.
                (vc1::FIELD, Some(last)) => {
                    extend(last, end)?;
                    continue;
                }
                _ => return Ok(None),
            };
            let stored = nal::escaped_length(payload, bits / 8) * 8 + bits % 8;
            let offset = start + PREFIX.len() + 1;
            slices.push(Slice {
                start: u32::try_from(start).map_err(|_| too_large())?,
                offset: u32::try_from(offset).map_err(|_| too_large())?,
                size: u32::try_from(end - offset).map_err(|_| too_large())?,
                header_bits: bits,
                stored_header_bits: stored,
                row,
            });
        }
        Ok(header.map(|h| (h, slices)))
    }

    /// A Simple or Main profile frame, as stored.
    fn simple_main_frame(
        &mut self,
        frame: &[u8],
        coding: &Coding,
        level: u8,
        steps: &mut Vec<Vc1Step>,
    ) -> Result<(), DecodeError> {
        self.begin_frame();
        let Some(mut header) = read(vc1::parse_picture(frame, coding, &self.limits))? else {
            self.stats.dropped_pictures += 1;
            return Ok(());
        };
        // RND is 1 for each I and BI picture and toggles at each P picture; B and skipped
        // pictures keep the last (8.3.7).
        match header.kind {
            PictureType::I | PictureType::Bi => self.rounding = true,
            PictureType::P => self.rounding = !self.rounding,
            PictureType::B | PictureType::Skipped => {}
        }
        header.rounding = self.rounding;
        let size = u32::try_from(frame.len()).map_err(|_| too_large())?;
        let bits = header.header_bits;
        let picture = Picture {
            format: format(coding, coding.size, level, false),
            coding: *coding,
            entry: Entry::default(),
            header,
            bitstream: frame.to_vec(),
            slices: vec![Slice {
                start: 0,
                offset: 0,
                size,
                header_bits: bits,
                stored_header_bits: bits,
                row: 0,
            }],
            tag: self.tag,
        };
        self.picture(picture, steps)
    }
}

/// A picture read and laid out, before its slot and references are chosen.
pub(super) struct Picture {
    pub(super) format: Format,
    pub(super) coding: Coding,
    pub(super) entry: Entry,
    pub(super) header: PictureHeader,
    pub(super) bitstream: Vec<u8>,
    pub(super) slices: Vec<Slice>,
    pub(super) tag: Option<u64>,
}

mod order;

/// Extends `slice` to the byte before `end`, taking in a BDU that can't be one of its own.
fn extend(slice: &mut Slice, end: usize) -> Result<(), DecodeError> {
    let end = u32::try_from(end).map_err(|_| too_large())?;
    slice.size = end.checked_sub(slice.offset).ok_or(DecodeError::Internal(
        "a VC-1 slice ending before it starts",
    ))?;
    Ok(())
}

/// A header read: refusals and limits stop the stream, anything else drops the picture.
fn read<T>(read: Result<T, Error>) -> Result<Option<T>, DecodeError> {
    match read {
        Ok(t) => Ok(Some(t)),
        Err(Error::Unsupported { what, .. }) => Err(unsupported(what)),
        Err(e @ Error::TooLarge { .. }) => Err(DecodeError::Limit(e)),
        Err(_) => Ok(None),
    }
}

fn too_large() -> DecodeError {
    DecodeError::Internal("a VC-1 picture past 4 GiB")
}

/// The format of pictures of `coding` in a sequence whose largest is `largest`: surfaces of
/// whole macroblocks, the picture's own size put out.
fn format(coding: &Coding, largest: (u32, u32), level: u8, interlaced: bool) -> Format {
    Format {
        codec: Codec::Vc1,
        profile_idc: coding.profile.number(),
        level_idc: level,
        bit_depth: 8,
        coded_extent: [largest.0, largest.1].map(|s| s.next_multiple_of(16)),
        crop: [0, 0, coding.size.0, coding.size.1],
        interlaced,
        slots: super::SLOTS,
        references: 2,
    }
}
