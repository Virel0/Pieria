//! The decoder's front: the stream taken a unit at a time, its headers read, each picture
//! decoded into a frame, and the frames given out in display order (clause 5.4).

use pieria_core::{Error, Limits};
use pieria_headers::nal;
use pieria_headers::vc1::{
    self, Coding, EntryPoint, FrameCoding, PictureHeader, PictureType, Sequence,
};

use crate::block::Escape;
use crate::drive::Slice;
use crate::frame::{Frame, Lines};
use crate::output::{Meta, Picture, Stats};
use crate::overlap::Rows;
use crate::pic::Pic;
use crate::state::{Mv, State};
use crate::tables::TABLES;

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

/// An anchor frame: an I or P picture, or a skipped one, kept to predict from.
#[derive(Debug, Clone, Copy)]
struct Anchor {
    /// Which of the decoder's frames holds it.
    frame: usize,
    meta: Meta,
    /// Whether a B picture may refer to it as its earlier anchor: not across a broken link.
    linked: bool,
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
    limits: Limits,
    mode: Mode,
    gathered: Option<Gathered>,
    /// The frames: the two anchors and the picture being decoded.
    frames: [Frame; 3],
    /// The anchor before the last, and the last.
    previous: Option<Anchor>,
    last: Option<Anchor>,
    /// Whether the last anchor waits to be given out.
    waiting: bool,
    pub(crate) state: State,
    rows: Rows,
    /// The last anchor's vector for each macroblock, for direct mode (clause 8.4.5.4).
    pub(crate) colocated: Vec<Mv>,
    /// The rounding control value of the Simple and Main profiles (clause 8.3.7).
    rounding: bool,
    /// Whether each frame's samples are at half range (`RANGEREDFRM`) as they stand.
    reduced: [bool; 3],
    /// A picture's samples changed on their way out (range reduction or mapping).
    scratch: Frame,
    tag: Option<u64>,
    /// Whether the entry point's range mapping is left to the caller.
    unmapped: bool,
    stats: Stats,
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

    /// What the decoder has done so far.
    pub fn stats(&self) -> Stats {
        self.stats
    }

    /// Takes the stream's next unit, giving `out` each picture that is ready. Fails on a
    /// stream past the limits; damage within a picture isn't an error: what it hides is
    /// concealed and counted.
    pub fn push(&mut self, unit: &[u8], out: &mut Sink<'_>) -> Result<(), Error> {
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

    /// Ends the stream: decodes the frame being gathered and gives out the last anchor.
    pub fn finish(&mut self, out: &mut Sink<'_>) -> Result<(), Error> {
        self.end_frame(out)?;
        self.put_out_anchor(out);
        Ok(())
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
                    if entry.is_some_and(|e| e.broken_link)
                        && let Some(last) = self.last.as_mut()
                    {
                        last.linked = false;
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
        crate::advanced::frame(self, &frame.units, &coding, meta, out)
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
        // RND is 1 for each I and BI picture and toggles at each P picture; B and skipped
        // pictures keep the last (clause 8.3.7).
        match header.kind {
            PictureType::I | PictureType::Bi => self.rounding = true,
            PictureType::P => self.rounding = !self.rounding,
            PictureType::B | PictureType::Skipped => {}
        }
        header.rounding = self.rounding;
        let rows = coding.macroblocks().1 as usize;
        let slices = [Slice {
            data,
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
        self.picture(coding, &header, &slices, meta, out)
    }

    /// Makes frame `slot` one of the picture's size, if it isn't.
    fn ready(&mut self, slot: usize, coding: &Coding) -> Result<(), Error> {
        let (w, h) = coding.macroblocks();
        let (w, h) = (w as usize, h as usize);
        if let Some(f) = self.frames.get_mut(slot)
            && !f.fits(w, h)
        {
            *f = Frame::new(w, h, &self.limits)?;
        }
        Ok(())
    }

    /// Decodes a progressive or interlaced frame picture, in its place among the anchors.
    pub(crate) fn picture(
        &mut self,
        coding: &Coding,
        header: &PictureHeader,
        slices: &[Slice<'_>],
        mut meta: Meta,
        out: &mut Sink<'_>,
    ) -> Result<(), Error> {
        let b = matches!(header.kind, PictureType::B | PictureType::Bi);
        // What the picture predicts from: frames of its own size only.
        let (mb_w, mb_h) = coding.macroblocks();
        let (mb_w, mb_h) = (mb_w as usize, mb_h as usize);
        let usable = |a: Option<Anchor>, frames: &[Frame; 3]| {
            a.filter(|a| frames.get(a.frame).is_some_and(|f| f.fits(mb_w, mb_h)))
        };
        let (fwd, bwd) = if b {
            (
                usable(self.previous.filter(|a| a.linked), &self.frames),
                usable(self.last, &self.frames),
            )
        } else {
            (usable(self.last, &self.frames), None)
        };
        let missing = match header.kind {
            PictureType::I | PictureType::Bi => b && self.last.is_none(),
            PictureType::P | PictureType::Skipped => fwd.is_none(),
            PictureType::B => fwd.is_none() || bwd.is_none(),
        };
        if missing {
            self.stats.skipped += 1;
            return Ok(());
        }
        if !b {
            self.put_out_anchor(out);
        }
        if header.kind == PictureType::Skipped {
            // A copy of its anchor (clause 8.3.1), with no motion.
            if let Some(last) = self.last {
                self.previous = Some(last);
                self.last = Some(Anchor { meta, ..last });
                self.waiting = true;
                self.colocated.clear();
            }
            return Ok(());
        }
        let used = [
            fwd.map(|a| a.frame),
            bwd.map(|a| a.frame),
            self.last.map(|a| a.frame),
        ];
        let slot = (0..3).find(|s| !used.contains(&Some(*s))).unwrap_or(0);
        self.ready(slot, coding)?;
        if let Some(reduced) = self.reduced.get_mut(slot) {
            *reduced = meta.range_reduced;
        }
        self.prepare_reference(header, fwd, meta.range_reduced);
        let mut cur = std::mem::take(self.frames.get_mut(slot).unwrap_or(&mut self.scratch));
        cur.interlaced = header.fcm != FrameCoding::Progressive;
        self.state.reset(mb_w, mb_h);
        self.rows.reset(mb_w);
        let frame_of = |a: Option<Anchor>| a.and_then(|a| self.frames.get(a.frame));
        // Overlap smoothing (clause 8.5): never in B pictures; at high quantizers, or where an
        // Advanced profile I or BI picture's `CONDOVER` asks for it.
        let overlap = coding.overlap
            && header.kind != PictureType::B
            && (header.pquant >= 9
                || (coding.profile == vc1::Profile::Advanced
                    && header.kind != PictureType::P
                    && header.condover != 0));
        let mut pic = Pic {
            bits: crate::bits::Bits::new(&[], 0),
            t: &TABLES,
            c: coding,
            h: header,
            st: &mut self.state,
            cur: &mut cur,
            lines: Lines::FRAME,
            fwd: frame_of(fwd),
            bwd: frame_of(bwd),
            rows: &mut self.rows,
            esc: Escape::default(),
            slice_top: 0,
            overlap,
            rnd: i32::from(header.rounding),
            mb_w,
            mb_h,
            colocated: &self.colocated,
        };
        let (concealed, damaged) = pic.decode(slices);
        if let Some(f) = self.frames.get_mut(slot) {
            *f = cur;
        }
        self.stats.pictures += 1;
        self.stats.concealed += u64::from(concealed);
        self.stats.damaged_slices += u64::from(damaged);
        meta.concealed = concealed;
        if b {
            self.emit(slot, &meta, out);
        } else {
            self.keep_motion(coding, header);
            self.previous = self.last;
            self.last = Some(Anchor {
                frame: slot,
                meta,
                linked: true,
            });
            self.waiting = true;
        }
        Ok(())
    }

    /// Readies the anchor a P or B picture predicts forward from: brought to the picture's
    /// range (clause 8.3.4.11), then remapped where the picture signals intensity
    /// compensation (8.3.8). The anchor has gone out by now, so it is changed in place, and
    /// the B pictures after predict from it as changed.
    fn prepare_reference(&mut self, header: &PictureHeader, fwd: Option<Anchor>, reduced: bool) {
        let Some(slot) = fwd.map(|a| a.frame) else {
            return;
        };
        let (Some(frame), Some(state)) = (self.frames.get_mut(slot), self.reduced.get_mut(slot))
        else {
            return;
        };
        if *state != reduced {
            crate::range::match_range(frame, reduced);
            *state = reduced;
        }
        if header.kind == PictureType::P
            && let Some((scale, shift)) = header.intensity
        {
            crate::range::intensity(frame, scale, shift);
        }
    }

    /// Keeps the vector of each macroblock of the anchor just decoded, for the direct mode of
    /// the B pictures before it (clause 8.4.5.4).
    fn keep_motion(&mut self, coding: &Coding, header: &PictureHeader) {
        self.colocated.clear();
        if header.kind != PictureType::P {
            return;
        }
        let (w, h) = (self.state.mb_w, self.state.mb_h);
        let main = coding.profile == vc1::Profile::Main;
        let interlaced = header.fcm == FrameCoding::FrameInterlace;
        self.colocated.resize(w * h * 4, Mv::default());
        for mby in 0..h {
            for mbx in 0..w {
                let mut mvs = [Mv::default(); 4];
                let place = |blk: usize| (mby * 2 + (blk >> 1)) * w * 2 + mbx * 2 + (blk & 1);
                for (blk, m) in mvs.iter_mut().enumerate() {
                    *m = self.state.mv.get(place(blk)).copied().unwrap_or_default();
                }
                if !interlaced {
                    // One vector for the macroblock (clause 8.4.5.4).
                    let (mut x, mut y) = crate::p_mb::four_mv_chroma(&mvs).unwrap_or((0, 0));
                    if main {
                        // Figure 68.
                        let one = |v: i32, at: usize, count: usize| {
                            let pos = (at as i32 * 8) + (v >> 2);
                            if pos < -8 {
                                v - (pos + 8) * 4
                            } else if pos > count as i32 * 8 {
                                v - (pos - count as i32 * 8) * 4
                            } else {
                                v
                            }
                        };
                        x = one(x, mbx, w);
                        y = one(y, mby, h);
                    }
                    mvs = [Mv {
                        x: x as i16,
                        y: y as i16,
                        ..Mv::default()
                    }; 4];
                }
                for (blk, m) in mvs.into_iter().enumerate() {
                    if let Some(slot) = self.colocated.get_mut(place(blk)) {
                        // An intra macroblock's vectors count as zero (clause 10.8.6.6).
                        *slot = if m.intra { Mv::default() } else { m };
                    }
                }
            }
        }
    }

    /// The limits the decoder works within.
    pub(crate) fn limits(&self) -> &Limits {
        &self.limits
    }

    /// Counts a picture whose header didn't read.
    pub(crate) fn count_dropped(&mut self) {
        self.stats.dropped += 1;
    }

    /// Gives out the last anchor, if it waits.
    fn put_out_anchor(&mut self, out: &mut Sink<'_>) {
        if let Some(last) = self.last
            && std::mem::take(&mut self.waiting)
        {
            self.emit(last.frame, &last.meta, out);
        }
    }

    /// Gives the picture in frame `slot` out.
    fn emit(&mut self, slot: usize, meta: &Meta, out: &mut Sink<'_>) {
        let Some(frame) = self.frames.get(slot) else {
            return;
        };
        self.stats.frames += 1;
        let mut meta = *meta;
        let range_map = std::mem::take(&mut meta.range_map);
        if !self.unmapped {
            meta.range_map = range_map;
        }
        let meta = &meta;
        let changed = crate::range::on_the_way_out(frame, meta, &mut self.scratch);
        let source = if changed { &self.scratch } else { frame };
        let planes = [source.plane(0).0, source.plane(1).0, source.plane(2).0];
        out(&Picture::new(meta, range_map, planes, frame));
    }
}
